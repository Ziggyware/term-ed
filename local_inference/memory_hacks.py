"""Best-effort memory / process hacks for the termed local ONNX sidecar.

This module implements the "all-10" memory hacks behind one small,
structured interface so the server packet can wire it up without caring
about platform details:

 1. lock_weights            pin weight pages in RAM (VirtualLock / mlock)
 2. large_pages             large/huge-page arena allocations
 3. mmap_weights            memory-map weight files instead of reading them
 4. shared_memory_ipc       file-backed shared-memory segment (ShmSegment)
 5. p_core_pinning          pin to performance cores on hybrid CPUs
 6. priority_boost          HIGH priority class (never realtime) + EcoQoS
                            opt-out on Windows; nice(-5) on POSIX (admin-gated)
 7. timer_resolution        timeBeginPeriod on Windows (paired at shutdown)
 8. numa_aware              NUMA node detection + node-local arena placement
 9. gpu_pinned_memory       CUDA cudaHostAlloc pinned host memory (ctypes)
10. protect_index_and_cache lock index / KV / prefix-cache buffers in RAM
    prefetch                PrefetchVirtualMemory / madvise(MADV_WILLNEED)

Contract
--------
* Everything is best-effort: MemoryHacks methods never raise to the caller.
  Failures are reported through ``.status`` / ``.status_dict()`` instead.
  The only exceptions are programmer errors in the pure helpers
  (``dirty_pages`` with a non-positive page size) and the explicitly
  specified ShmSegment errors (ValueError on oversize payload,
  TimeoutError on request timeout, RuntimeError on a handler error reply).
* Admin-gated hacks never attempt privileged calls when
  ``admin_opt_in`` is false. Their status detail then contains exactly
  ``"skipped: admin opt-in off"``. Admin-gated means: large pages,
  POSIX nice(-5), and locking more than ``SAFE_LOCK_BYTES`` (64 MiB)
  total. Safe hacks (mmap, prefetch, small locks, Windows priority /
  timer / CPU sets) run by default.
* ``status[key]["effective"]`` is honest and current: it flips True only
  after the hack has actually taken effect (a lock succeeded, an arena
  really got large pages, affinity was really set, ...), and back to
  False at shutdown for hacks that held resources. ``requested`` mirrors
  the config. ``detail`` always explains the current state in plain text.
* Windows ctypes paths are import-safe on POSIX and vice versa: every
  ``ctypes.windll`` access is guarded by a platform check, and all
  Windows code is unverified in the Linux sandbox (noted in details
  where relevant).

Prefix-cache persistence helpers (``save_prefix_cache`` /
``load_prefix_cache``) and the write-watch helper (``get_write_watch``)
live here too; see their docstrings for the on-disk format.
"""

from __future__ import annotations

import base64
import ctypes
import hashlib
import json
import mmap
import os
import re
import secrets
import struct
import sys
import tempfile
import threading
import time
from pathlib import Path

__all__ = [
    "DEFAULT_MEMORY_CONFIG",
    "STATUS_KEYS",
    "SAFE_LOCK_BYTES",
    "SHM_SEGMENT_BYTES",
    "SHM_HEADER_BYTES",
    "SHM_MAGIC",
    "SHM_VERSION",
    "SHM_STATE_IDLE",
    "SHM_STATE_REQUEST",
    "SHM_STATE_RESPONSE",
    "SHM_STATE_ERROR",
    "SHM_KIND_EMBEDDINGS",
    "SHM_KIND_RERANK",
    "MemoryHacks",
    "ArenaBuffer",
    "PinnedBuffer",
    "ShmSegment",
    "select_p_core_mask",
    "parse_linux_topology",
    "auto_lock_cap_bytes",
    "dirty_pages",
    "save_prefix_cache",
    "load_prefix_cache",
    "get_write_watch",
]

# --------------------------------------------------------------------------
# Configuration
# --------------------------------------------------------------------------

DEFAULT_MEMORY_CONFIG: dict = {
    "admin_opt_in": False,
    "lock_weights": True,
    "large_pages": True,
    "mmap_weights": True,
    "shared_memory_ipc": True,
    "p_core_pinning": True,
    "priority_boost": True,
    "timer_resolution_ms": 1,
    "numa_aware": True,
    "gpu_pinned_memory": True,
    "prefetch": True,
    "protect_index_and_cache": True,
    "max_locked_mb": 0,
}

#: Status keys, exactly these, in this order.
STATUS_KEYS = (
    "lock_weights",
    "large_pages",
    "mmap_weights",
    "shared_memory_ipc",
    "p_core_pinning",
    "priority_boost",
    "timer_resolution",
    "numa_aware",
    "gpu_pinned_memory",
    "prefetch",
    "protect_index_and_cache",
)

#: Locking up to this many bytes total is attempted without admin opt-in;
#: beyond it, locking is admin-gated. 64 MiB.
SAFE_LOCK_BYTES = 64 * 1024 * 1024

_PAGE_SIZE = mmap.PAGESIZE
_IS_WINDOWS = sys.platform.startswith("win")
_IS_LINUX = sys.platform.startswith("linux")
_SKIPPED_ADMIN = "skipped: admin opt-in off"


def _merge_config(config: dict | None) -> dict:
    """Merge ``config`` over DEFAULT_MEMORY_CONFIG.

    Accepts either the memory sub-dict itself or a whole config dict with
    the memory settings nested under ``"memory"`` (the Rust config-json
    shape); the nested form is unwrapped when no known keys are present
    at the top level. Unknown keys are ignored. Values are coerced to
    bool/int so status reporting is always JSON-friendly.
    """
    merged = dict(DEFAULT_MEMORY_CONFIG)
    if not config:
        return merged
    source = dict(config)
    if not any(k in source for k in DEFAULT_MEMORY_CONFIG):
        nested = source.get("memory")
        if isinstance(nested, dict):
            source = dict(nested)
    for key, default in DEFAULT_MEMORY_CONFIG.items():
        if key not in source:
            continue
        value = source[key]
        if isinstance(default, bool):
            merged[key] = bool(value)
        else:
            try:
                merged[key] = int(value)
            except (TypeError, ValueError):
                merged[key] = default
    merged["timer_resolution_ms"] = max(0, min(15, merged["timer_resolution_ms"]))
    merged["max_locked_mb"] = max(0, merged["max_locked_mb"])
    return merged


# --------------------------------------------------------------------------
# Pure helpers (unit-testable, no syscalls)
# --------------------------------------------------------------------------


def auto_lock_cap_bytes(total_ram: int, max_locked_mb: int) -> int:
    """Cap on total locked (pinned-in-RAM) bytes.

    * ``max_locked_mb > 0``: the explicit cap, but never more than 75% of
      total RAM when RAM is known (locking nearly all RAM would starve
      the rest of the system even if the user asked for it).
    * ``max_locked_mb == 0`` (auto): ``min(50% of RAM, 4 GiB)``. Half of
      RAM leaves the OS and other processes room to breathe; the 4 GiB
      ceiling keeps a huge-RAM machine from pinning absurd amounts for a
      local inference sidecar. Raise it explicitly via max_locked_mb.
    * Unknown RAM (``total_ram <= 0``) with auto: 256 MiB fallback.
    """
    if max_locked_mb and max_locked_mb > 0:
        explicit = int(max_locked_mb) * 1024 * 1024
        if total_ram and total_ram > 0:
            return min(explicit, (int(total_ram) * 3) // 4)
        return explicit
    if not total_ram or total_ram <= 0:
        return 256 * 1024 * 1024
    return min(int(total_ram) // 2, 4 * 1024 * 1024 * 1024)


def dirty_pages(old: bytes, new: bytes, page_size: int = 4096) -> list[int]:
    """Indices of pages in ``new`` whose content differs from ``old``.

    Pages present in ``new`` but beyond the end of ``old`` count as
    dirty; pages removed by truncation do not (nothing is written for
    them). Raises ValueError for a non-positive page size (programmer
    error in a pure helper).
    """
    if page_size <= 0:
        raise ValueError("page_size must be positive")
    dirty: list[int] = []
    total = (len(new) + page_size - 1) // page_size
    for index in range(total):
        start = index * page_size
        if old[start:start + page_size] != new[start:start + page_size]:
            dirty.append(index)
    return dirty


def _normalize_topology(entries: list[dict]) -> list[dict]:
    """Normalize topology entries and (re)compute smt_sibling flags.

    The first logical CPU seen for each (physical_id, core_id) pair is
    the primary; later ones for the same physical core are SMT siblings.
    """
    normalized: list[dict] = []
    seen_cores: set = set()
    for entry in sorted(entries, key=lambda e: int(e.get("cpu", 0))):
        cpu = int(entry.get("cpu", 0))
        physical_id = entry.get("physical_id", 0)
        core_id = entry.get("core_id", cpu)
        key = (physical_id, core_id)
        sibling = key in seen_cores
        seen_cores.add(key)
        normalized.append(
            {
                "cpu": cpu,
                "efficiency_class": int(entry.get("efficiency_class", 0) or 0),
                "physical_id": physical_id,
                "core_id": core_id,
                "smt_sibling": sibling,
            }
        )
    return normalized


def select_p_core_mask(topology: list[dict]) -> list[int]:
    """Pick performance-core logical CPUs from a topology list.

    Entries are ``{cpu, efficiency_class, physical_id, core_id,
    smt_sibling}``. Higher efficiency_class means a faster core class
    (Windows EfficiencyClass semantics; on Linux cpu_capacity is mapped
    onto the same field, higher = faster). Only the highest class is
    selected, one logical CPU per physical core, preferring the
    non-SMT-sibling thread and then the lowest CPU number. Returns a
    sorted list of CPU indices ([] for empty topology).
    """
    if not topology:
        return []
    entries = _normalize_topology(
        [
            {
                "cpu": e.get("cpu", 0),
                "efficiency_class": e.get("efficiency_class", 0),
                "physical_id": e.get("physical_id", 0),
                "core_id": e.get("core_id", e.get("cpu", 0)),
            }
            for e in topology
        ]
    )
    # Respect an explicit smt_sibling flag from the caller when present:
    # _normalize_topology recomputes it from duplicate cores, which agrees
    # with well-formed input; if the caller marked the first thread of a
    # core as the sibling, prefer the unmarked one instead.
    explicit = {int(e.get("cpu", 0)): bool(e.get("smt_sibling")) for e in topology}
    for entry in entries:
        if entry["cpu"] in explicit:
            entry["smt_sibling"] = explicit[entry["cpu"]] and entry["smt_sibling"] \
                if entry["smt_sibling"] else explicit[entry["cpu"]]

    highest = max(e["efficiency_class"] for e in entries)
    best_by_core: dict = {}
    for entry in entries:
        if entry["efficiency_class"] != highest:
            continue
        key = (entry["physical_id"], entry["core_id"])
        rank = (1 if entry["smt_sibling"] else 0, entry["cpu"])
        current = best_by_core.get(key)
        if current is None or rank < current[0]:
            best_by_core[key] = (rank, entry["cpu"])
    return sorted(cpu for _rank, cpu in best_by_core.values())


def parse_linux_topology(source) -> list[dict]:
    """Parse Linux CPU topology into normalized entries.

    Accepts three shapes:

    * ``str``: /proc/cpuinfo text. ``processor``, ``physical id`` and
      ``core id`` fields are read per block. cpuinfo does not expose a
      P/E efficiency class, so efficiency_class is 0 for every CPU.
    * ``dict``: sysfs-like mapping, either ``{cpu_index: {...}}`` or
      ``{"cpu0": {...}, ...}`` where each value may carry
      ``physical_package_id`` / ``physical_id``, ``core_id``,
      ``cpu_capacity`` (mapped to efficiency_class; higher = faster)
      and/or ``efficiency_class``.
    * ``list[dict]``: already-shaped entries, normalized as-is.

    Returns entries ``{cpu, efficiency_class, physical_id, core_id,
    smt_sibling}`` sorted by cpu, with smt_sibling computed from
    duplicate (physical_id, core_id) pairs.
    """
    entries: list[dict] = []
    if isinstance(source, str):
        block: dict = {}
        blocks: list[dict] = []
        for line in source.splitlines():
            if not line.strip():
                if block:
                    blocks.append(block)
                    block = {}
                continue
            if ":" in line:
                key, _, value = line.partition(":")
                block[key.strip().lower()] = value.strip()
        if block:
            blocks.append(block)
        for block in blocks:
            if "processor" not in block:
                continue
            try:
                cpu = int(block["processor"])
            except ValueError:
                continue
            entries.append(
                {
                    "cpu": cpu,
                    "efficiency_class": 0,
                    "physical_id": _int_or(block.get("physical id"), 0),
                    "core_id": _int_or(block.get("core id"), cpu),
                }
            )
    elif isinstance(source, dict):
        for key, value in source.items():
            if not isinstance(value, dict):
                continue
            cpu = value.get("cpu")
            if cpu is None:
                match = re.search(r"(\d+)$", str(key))
                cpu = int(match.group(1)) if match else 0
            capacity = value.get("cpu_capacity")
            efficiency = value.get("efficiency_class")
            if efficiency is None:
                efficiency = capacity if capacity is not None else 0
            entries.append(
                {
                    "cpu": int(cpu),
                    "efficiency_class": _int_or(efficiency, 0),
                    "physical_id": value.get(
                        "physical_id", value.get("physical_package_id", 0)
                    ),
                    "core_id": value.get("core_id", int(cpu)),
                }
            )
    elif isinstance(source, (list, tuple)):
        for value in source:
            if isinstance(value, dict):
                entries.append(dict(value))
    return _normalize_topology(entries)


def _int_or(value, default: int) -> int:
    try:
        return int(value)
    except (TypeError, ValueError):
        return default


def _parse_cpu_list(text: str) -> list[int]:
    """Parse a Linux cpulist string like "0-3,8,10-11" into CPU indices."""
    cpus: list[int] = []
    for part in text.strip().split(","):
        part = part.strip()
        if not part:
            continue
        if "-" in part:
            lo, _, hi = part.partition("-")
            try:
                cpus.extend(range(int(lo), int(hi) + 1))
            except ValueError:
                continue
        else:
            try:
                cpus.append(int(part))
            except ValueError:
                continue
    return cpus


# --------------------------------------------------------------------------
# Platform plumbing (all guarded; import-safe everywhere)
# --------------------------------------------------------------------------


def _total_ram_bytes() -> int:
    """Total physical RAM in bytes, or 0 when it cannot be determined."""
    try:
        if _IS_WINDOWS:
            kernel32 = _kernel32()

            class _MemoryStatusEx(ctypes.Structure):
                _fields_ = [
                    ("dwLength", ctypes.c_uint32),
                    ("dwMemoryLoad", ctypes.c_uint32),
                    ("ullTotalPhys", ctypes.c_uint64),
                    ("ullAvailPhys", ctypes.c_uint64),
                    ("ullTotalPageFile", ctypes.c_uint64),
                    ("ullAvailPageFile", ctypes.c_uint64),
                    ("ullTotalVirtual", ctypes.c_uint64),
                    ("ullAvailVirtual", ctypes.c_uint64),
                    ("ullAvailExtendedVirtual", ctypes.c_uint64),
                ]

            status = _MemoryStatusEx()
            status.dwLength = ctypes.sizeof(status)
            if kernel32.GlobalMemoryStatusEx(ctypes.byref(status)):
                return int(status.ullTotalPhys)
            return 0
        pages = os.sysconf("SC_PHYS_PAGES")
        page_size = os.sysconf("SC_PAGE_SIZE")
        return int(pages) * int(page_size)
    except Exception:
        return 0


_kernel32_cache = None
_winmm_cache = None
_libc_cache = None


def _kernel32():
    """kernel32 with argtypes set so 64-bit pointers are never truncated.

    Windows-only; callers must guard with _IS_WINDOWS. Unverified in the
    Linux sandbox.
    """
    global _kernel32_cache
    if _kernel32_cache is not None:
        return _kernel32_cache
    k = ctypes.WinDLL("kernel32", use_last_error=True)
    vp, sz, u32, i32 = ctypes.c_void_p, ctypes.c_size_t, ctypes.c_uint32, ctypes.c_int32
    k.GetCurrentProcess.restype = vp
    k.GetCurrentProcess.argtypes = []
    k.GetCurrentThread.restype = vp
    k.GetCurrentThread.argtypes = []
    k.VirtualAlloc.restype = vp
    k.VirtualAlloc.argtypes = [vp, sz, u32, u32]
    k.VirtualAllocExNuma.restype = vp
    k.VirtualAllocExNuma.argtypes = [vp, vp, sz, u32, u32, u32]
    k.VirtualFree.restype = i32
    k.VirtualFree.argtypes = [vp, sz, u32]
    k.VirtualLock.restype = i32
    k.VirtualLock.argtypes = [vp, sz]
    k.VirtualUnlock.restype = i32
    k.VirtualUnlock.argtypes = [vp, sz]
    k.GetLargePageMinimum.restype = sz
    k.GetLargePageMinimum.argtypes = []
    k.SetPriorityClass.restype = i32
    k.SetPriorityClass.argtypes = [vp, u32]
    k.GetPriorityClass.restype = u32
    k.GetPriorityClass.argtypes = [vp]
    k.SetProcessInformation.restype = i32
    k.SetProcessInformation.argtypes = [vp, i32, vp, u32]
    k.GetProcessWorkingSetSizeEx.restype = i32
    k.GetProcessWorkingSetSizeEx.argtypes = [
        vp, ctypes.POINTER(sz), ctypes.POINTER(sz), ctypes.POINTER(u32)]
    k.SetProcessWorkingSetSizeEx.restype = i32
    k.SetProcessWorkingSetSizeEx.argtypes = [vp, sz, sz, u32]
    k.PrefetchVirtualMemory.restype = i32
    k.PrefetchVirtualMemory.argtypes = [vp, sz, vp, u32]
    k.GetWriteWatch.restype = u32
    k.GetWriteWatch.argtypes = [
        u32, vp, sz, vp, ctypes.POINTER(sz), ctypes.POINTER(u32)]
    k.GetSystemCpuSetInformation.restype = i32
    k.GetSystemCpuSetInformation.argtypes = [
        vp, u32, ctypes.POINTER(u32), vp, u32]
    k.SetProcessDefaultCpuSets.restype = i32
    k.SetProcessDefaultCpuSets.argtypes = [vp, vp, u32]
    k.GetNumaHighestNodeNumber.restype = i32
    k.GetNumaHighestNodeNumber.argtypes = [ctypes.POINTER(u32)]
    k.GetCurrentProcessorNumber.restype = u32
    k.GetCurrentProcessorNumber.argtypes = []
    k.GetNumaProcessorNode.restype = i32
    k.GetNumaProcessorNode.argtypes = [ctypes.c_ubyte, ctypes.POINTER(ctypes.c_uint16)]
    k.GlobalMemoryStatusEx.restype = i32
    k.GlobalMemoryStatusEx.argtypes = [vp]
    # Optional newer APIs: present on Windows 11 / Server 2022+.
    if hasattr(k, "SetThreadSelectedCpuSets"):
        k.SetThreadSelectedCpuSets.restype = i32
        k.SetThreadSelectedCpuSets.argtypes = [vp, vp, u32]
    _kernel32_cache = k
    return k


def _winmm():
    global _winmm_cache
    if _winmm_cache is None:
        _winmm_cache = ctypes.WinDLL("winmm", use_last_error=True)
        _winmm_cache.timeBeginPeriod.restype = ctypes.c_uint32
        _winmm_cache.timeBeginPeriod.argtypes = [ctypes.c_uint32]
        _winmm_cache.timeEndPeriod.restype = ctypes.c_uint32
        _winmm_cache.timeEndPeriod.argtypes = [ctypes.c_uint32]
    return _winmm_cache


def _libc():
    """POSIX libc handle for mlock/madvise/mbind/getcpu. POSIX-only."""
    global _libc_cache
    if _libc_cache is None:
        libc = ctypes.CDLL(None, use_errno=True)
        vp, sz = ctypes.c_void_p, ctypes.c_size_t
        for name in ("mlock", "munlock", "madvise"):
            fn = getattr(libc, name, None)
            if fn is not None:
                fn.restype = ctypes.c_int
                fn.argtypes = [vp, sz, ctypes.c_int] if name == "madvise" else [vp, sz]
        if hasattr(libc, "mbind"):
            libc.mbind.restype = ctypes.c_int
            libc.mbind.argtypes = [vp, sz, ctypes.c_int, vp, sz, ctypes.c_uint]
        if hasattr(libc, "getcpu"):
            libc.getcpu.restype = ctypes.c_int
            libc.getcpu.argtypes = [
                ctypes.POINTER(ctypes.c_uint),
                ctypes.POINTER(ctypes.c_uint),
                vp,
            ]
        _libc_cache = libc
    return _libc_cache


def _enable_windows_privilege(name: str) -> bool:
    """Best-effort enable of a token privilege (admin opt-in path only).

    Used for SeLockMemoryPrivilege (large pages) and
    SeIncreaseWorkingSetPrivilege (working-set raise). Windows-only,
    unverified in the Linux sandbox.
    """
    try:
        advapi32 = ctypes.WinDLL("advapi32", use_last_error=True)
        kernel32 = _kernel32()

        class _Luid(ctypes.Structure):
            _fields_ = [("LowPart", ctypes.c_uint32), ("HighPart", ctypes.c_int32)]

        class _LuidAndAttributes(ctypes.Structure):
            _fields_ = [("Luid", _Luid), ("Attributes", ctypes.c_uint32)]

        class _TokenPrivileges(ctypes.Structure):
            _fields_ = [
                ("PrivilegeCount", ctypes.c_uint32),
                ("Privileges", _LuidAndAttributes * 1),
            ]

        advapi32.OpenProcessToken.restype = ctypes.c_int32
        advapi32.OpenProcessToken.argtypes = [
            ctypes.c_void_p, ctypes.c_uint32, ctypes.POINTER(ctypes.c_void_p)]
        advapi32.LookupPrivilegeValueW.restype = ctypes.c_int32
        advapi32.LookupPrivilegeValueW.argtypes = [
            ctypes.c_wchar_p, ctypes.c_wchar_p, ctypes.POINTER(_Luid)]
        advapi32.AdjustTokenPrivileges.restype = ctypes.c_int32
        advapi32.AdjustTokenPrivileges.argtypes = [
            ctypes.c_void_p, ctypes.c_int32, ctypes.POINTER(_TokenPrivileges),
            ctypes.c_uint32, ctypes.c_void_p, ctypes.c_void_p]
        kernel32.CloseHandle.restype = ctypes.c_int32
        kernel32.CloseHandle.argtypes = [ctypes.c_void_p]

        token = ctypes.c_void_p()
        token_adjust = 0x0020
        token_query = 0x0008
        if not advapi32.OpenProcessToken(
            kernel32.GetCurrentProcess(), token_adjust | token_query,
            ctypes.byref(token),
        ):
            return False
        try:
            luid = _Luid()
            if not advapi32.LookupPrivilegeValueW(None, name, ctypes.byref(luid)):
                return False
            privileges = _TokenPrivileges()
            privileges.PrivilegeCount = 1
            privileges.Privileges[0].Luid = luid
            privileges.Privileges[0].Attributes = 0x00000002  # SE_PRIVILEGE_ENABLED
            if not advapi32.AdjustTokenPrivileges(
                token, 0, ctypes.byref(privileges), 0, None, None
            ):
                return False
            # AdjustTokenPrivileges can succeed yet not assign the
            # privilege; ERROR_NOT_ALL_ASSIGNED (1300) signals that.
            return ctypes.get_last_error() != 1300
        finally:
            kernel32.CloseHandle(token)
    except Exception:
        return False


def get_write_watch(address: int, size: int) -> list[int] | None:
    """Dirty page base addresses in a MEM_WRITE_WATCH arena (Windows).

    Calls GetWriteWatch with WRITE_WATCH_FLAG_RESET, so each call
    returns the pages written since the previous call (incremental
    dirty tracking for prefix-cache persistence from a live arena).
    The region must have been allocated with MEM_WRITE_WATCH (the
    normal-page arena path in this module does that; large-page arenas
    cannot use write watch). Returns None on non-Windows platforms or
    on any failure — POSIX callers fall back to hash-diffing pages
    with dirty_pages().
    """
    if not _IS_WINDOWS or not address or size <= 0:
        return None
    try:
        kernel32 = _kernel32()
        write_watch_flag_reset = 0x01
        count = ctypes.c_size_t(0)
        granularity = ctypes.c_uint32(0)
        # First call sizes the buffer (ERROR_MORE_DATA = 234 expected).
        kernel32.GetWriteWatch(
            write_watch_flag_reset, ctypes.c_void_p(address),
            ctypes.c_size_t(size), None,
            ctypes.byref(count), ctypes.byref(granularity),
        )
        if count.value == 0:
            return []
        addresses = (ctypes.c_void_p * count.value)()
        result = kernel32.GetWriteWatch(
            write_watch_flag_reset, ctypes.c_void_p(address),
            ctypes.c_size_t(size), addresses,
            ctypes.byref(count), ctypes.byref(granularity),
        )
        if result != 0:
            return None
        return sorted({int(a) for a in addresses[:count.value] if a})
    except Exception:
        return None


# --------------------------------------------------------------------------
# Buffers returned by arena / pinned allocation
# --------------------------------------------------------------------------


class _BaseBuffer:
    """Shared-memory buffer handle: raw address + numpy view + close.

    ``numpy_view()`` returns an array that shares the underlying memory
    (no copy). Views must not be used after ``close()`` — the memory is
    released and the view would dangle.
    """

    def __init__(self, address: int, size: int, closer, label: str = ""):
        self.address = int(address)
        self.size = int(size)
        self.label = label
        self._closer = closer
        self._closed = False
        self._lock = threading.Lock()

    @property
    def closed(self) -> bool:
        return self._closed

    def numpy_view(self, dtype: str = "uint8"):
        """Numpy array sharing this buffer's memory (truncated to whole
        elements of ``dtype``). Raises ValueError after close()."""
        if self._closed:
            raise ValueError("buffer is closed")
        import numpy as np

        raw = (ctypes.c_uint8 * self.size).from_address(self.address)
        view = np.ctypeslib.as_array(raw)
        if dtype != "uint8":
            view = view.view(np.dtype(dtype))
        return view

    def close(self) -> None:
        with self._lock:
            if self._closed:
                return
            self._closed = True
            closer, self._closer = self._closer, None
        if closer is not None:
            try:
                closer()
            except Exception:
                pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
        return False

    def __del__(self):  # best-effort; explicit close() is preferred
        try:
            self.close()
        except Exception:
            pass


class ArenaBuffer(_BaseBuffer):
    """Arena allocation; ``large_pages`` is True only when the memory
    really is backed by large/huge pages (never claimed on fallback)."""

    def __init__(self, address, size, large_pages: bool, closer, label=""):
        super().__init__(address, size, closer, label)
        self.large_pages = bool(large_pages)


class PinnedBuffer(_BaseBuffer):
    """CUDA pinned (page-locked) host buffer from cudaHostAlloc."""

    pinned = True


def _buffer_address_len(buf) -> tuple[int, int] | None:
    """(address, byte length) for numpy arrays / bytes-like / mmap.

    Returns None for anything else or empty buffers. Non-contiguous
    numpy arrays are refused (locking a strided view would pin the
    wrong span). The caller must keep a reference to ``buf`` for as
    long as the address is used.
    """
    try:
        import numpy as np

        if isinstance(buf, np.ndarray):
            if buf.size == 0 or not buf.flags["C_CONTIGUOUS"]:
                return None
            return int(buf.ctypes.data), int(buf.nbytes)
        view = memoryview(buf)
        if view.nbytes == 0:
            return None
        if view.format not in (None, "B", "b", "c"):
            view = view.cast("B")
        if not view.contiguous:
            return None
        array = np.frombuffer(view, dtype=np.uint8)
        return int(array.ctypes.data), int(view.nbytes)
    except Exception:
        pass
    # Fallback without numpy: writable buffers via ctypes.
    try:
        view = memoryview(buf)
        if view.nbytes == 0 or view.readonly:
            return None
        raw = (ctypes.c_char * view.nbytes).from_buffer(buf)
        return int(ctypes.addressof(raw)), int(view.nbytes)
    except Exception:
        return None


# --------------------------------------------------------------------------
# Shared-memory IPC segment (hack 4)
# --------------------------------------------------------------------------

SHM_SEGMENT_BYTES = 8 * 1024 * 1024
SHM_HEADER_BYTES = 64
SHM_MAGIC = 0x544D5348
SHM_VERSION = 1
SHM_STATE_IDLE = 0
SHM_STATE_REQUEST = 1
SHM_STATE_RESPONSE = 2
SHM_STATE_ERROR = 3
SHM_KIND_EMBEDDINGS = 1
SHM_KIND_RERANK = 2

# magic, version, state, kind, sequence, payload_len, capacity, reserved
_SHM_HEADER = struct.Struct("<IIIIQIII")
assert _SHM_HEADER.size == 36  # padded to SHM_HEADER_BYTES with zeros


class ShmSegment:
    """File-backed shared-memory segment for embeddings / rerank IPC.

    Layout: 64-byte little-endian header (struct "<IIIIQIII" + zero
    padding: magic u32 0x544D5348, version u32=1, state u32
    0=idle/1=request/2=response/3=error, kind u32 1=embeddings/
    2=rerank, sequence u64, payload_len u32, capacity u32,
    reserved u32) followed by a UTF-8 JSON payload at offset 64.
    Segment size is SHM_SEGMENT_BYTES (8 MiB), so payload capacity is
    8 MiB - 64 bytes.

    Protocol: the client writes payload + length + kind + sequence
    first, flushes, then flips state to request and flushes again
    (mmap flush; FlushViewOfFile on Windows). The server polls for
    state=request, runs the handler, and replies the same way with
    state=response (or error) preserving the sequence. The client
    only accepts a response whose sequence matches its request, so a
    late/stale response from an earlier timed-out request is ignored.
    Polling uses short sleeps with 0.2ms -> 2ms backoff: simple,
    portable, and plenty fast next to inference latency; there is no
    cross-process event object to leak or deadlock on.

    One client and one server per segment; not safe for concurrent
    requests on the same segment.
    """

    def __init__(self, path: str, fileobj, mm: mmap.mmap):
        self.path = str(path)
        self._file = fileobj
        self._mm = mm
        self._closed = False
        self._counter = secrets.randbits(31)
        self.capacity = SHM_SEGMENT_BYTES - SHM_HEADER_BYTES

    # -- construction ------------------------------------------------------

    @classmethod
    def create(cls, cache_dir: str | Path) -> "ShmSegment":
        """Create a fresh segment file in ``cache_dir``.

        The directory is created with mode 0o700 on POSIX when it does
        not exist (user-private; an existing directory's permissions
        are left alone). The segment file is
        ``termed-shm-<16 hex>.seg`` created O_EXCL with mode 0o600.
        """
        directory = Path(cache_dir)
        existed = directory.exists()
        directory.mkdir(parents=True, exist_ok=True)
        if not existed and os.name == "posix":
            try:
                os.chmod(directory, 0o700)
            except OSError:
                pass
        for _attempt in range(16):
            name = f"termed-shm-{secrets.token_hex(8)}.seg"
            path = directory / name
            try:
                fd = os.open(path, os.O_CREAT | os.O_EXCL | os.O_RDWR, 0o600)
            except FileExistsError:
                continue
            try:
                os.ftruncate(fd, SHM_SEGMENT_BYTES)
                fileobj = os.fdopen(fd, "r+b")
            except Exception:
                os.close(fd)
                try:
                    os.unlink(path)
                except OSError:
                    pass
                raise
            mm = mmap.mmap(fileobj.fileno(), SHM_SEGMENT_BYTES,
                           access=mmap.ACCESS_WRITE)
            segment = cls(str(path), fileobj, mm)
            segment._write_message(SHM_STATE_IDLE, 0, 0, b"")
            return segment
        raise FileExistsError("could not allocate a unique segment name")

    @classmethod
    def open(cls, path: str | Path) -> "ShmSegment":
        """Open an existing segment file. Raises ValueError when the
        file is not a valid segment (bad magic/version/size)."""
        fileobj = open(path, "r+b")
        try:
            size = os.fstat(fileobj.fileno()).st_size
            if size < SHM_SEGMENT_BYTES:
                raise ValueError(f"segment file too small: {size} bytes")
            mm = mmap.mmap(fileobj.fileno(), SHM_SEGMENT_BYTES,
                           access=mmap.ACCESS_WRITE)
            magic, version = struct.unpack_from("<II", mm, 0)
            if magic != SHM_MAGIC or version != SHM_VERSION:
                mm.close()
                raise ValueError("not a termed shared-memory segment")
            return cls(str(path), fileobj, mm)
        except Exception:
            fileobj.close()
            raise

    # -- header / payload plumbing -----------------------------------------

    def _read_header(self) -> tuple:
        return _SHM_HEADER.unpack_from(self._mm, 0)

    def _write_message(self, state: int, kind: int, sequence: int,
                       payload: bytes) -> None:
        # Payload and header fields first, state flip last, flushing
        # between: a peer that observes the new state must also observe
        # the payload that belongs to it.
        if payload:
            self._mm[SHM_HEADER_BYTES:SHM_HEADER_BYTES + len(payload)] = payload
        header = _SHM_HEADER.pack(
            SHM_MAGIC, SHM_VERSION, SHM_STATE_IDLE, kind, sequence,
            len(payload), self.capacity, 0,
        )
        self._mm[0:_SHM_HEADER.size] = header
        self._mm.flush()
        struct.pack_into("<I", self._mm, 8, state)
        self._mm.flush()

    @staticmethod
    def _poll(deadline: float, check):
        """Poll ``check()`` until it returns non-None or deadline passes.

        Sleeps 0.2ms doubling to a 2ms ceiling."""
        delay = 0.0002
        while True:
            result = check()
            if result is not None:
                return result
            remaining = deadline - time.monotonic()
            if remaining <= 0:
                return None
            time.sleep(min(delay, remaining))
            delay = min(delay * 2, 0.002)

    # -- server side --------------------------------------------------------

    def serve_once(self, handler, timeout_s: float = 5.0) -> bool:
        """Wait for one request, run ``handler(kind, payload) -> dict``,
        and write the response. Returns True when a request was handled
        (including handler errors, reported as state=error with
        ``{"error": ...}``), False on timeout. The request sequence is
        preserved in the response."""
        if timeout_s < 0:
            raise ValueError("timeout_s must be >= 0")
        deadline = time.monotonic() + timeout_s

        def check():
            _magic, _ver, state, kind, sequence, payload_len, _cap, _res = \
                self._read_header()
            if state != SHM_STATE_REQUEST:
                return None
            if payload_len > self.capacity:
                return (kind, sequence, None,
                        f"payload_len {payload_len} exceeds capacity")
            raw = bytes(self._mm[SHM_HEADER_BYTES:
                                  SHM_HEADER_BYTES + payload_len])
            # Re-check the header so a torn read is not acted on.
            again = self._read_header()
            if again[2] != SHM_STATE_REQUEST or again[4] != sequence:
                return None
            try:
                payload = json.loads(raw.decode("utf-8")) if raw else {}
            except (ValueError, UnicodeDecodeError) as exc:
                return (kind, sequence, None, f"invalid request payload: {exc}")
            if not isinstance(payload, dict):
                return (kind, sequence, None, "request payload is not an object")
            return (kind, sequence, payload, None)

        found = self._poll(deadline, check)
        if found is None:
            return False
        kind, sequence, payload, error = found
        if error is not None:
            self._write_message(
                SHM_STATE_ERROR, kind, sequence,
                json.dumps({"error": error}).encode("utf-8"))
            return True
        try:
            response = handler(kind, payload)
            if not isinstance(response, dict):
                raise TypeError("handler must return a dict")
            encoded = json.dumps(response).encode("utf-8")
            if len(encoded) > self.capacity:
                raise ValueError(
                    f"response of {len(encoded)} bytes exceeds segment "
                    f"capacity {self.capacity}")
        except Exception as exc:
            self._write_message(
                SHM_STATE_ERROR, kind, sequence,
                json.dumps({"error": f"{type(exc).__name__}: {exc}"}).encode("utf-8"))
            return True
        self._write_message(SHM_STATE_RESPONSE, kind, sequence, encoded)
        return True

    # -- client side --------------------------------------------------------

    def request(self, kind: int, payload: dict,
                timeout_s: float = 5.0) -> dict:
        """Send one request and wait for its response.

        Raises ValueError when the JSON payload exceeds segment
        capacity (before touching the segment), TimeoutError when no
        matching response arrives in time, and RuntimeError when the
        server replied with an error state. Responses carrying a
        different sequence (stale replies to earlier requests) are
        ignored while waiting.
        """
        if kind not in (SHM_KIND_EMBEDDINGS, SHM_KIND_RERANK):
            raise ValueError(f"unknown segment kind: {kind!r}")
        if not isinstance(payload, dict):
            raise TypeError("payload must be a dict")
        if timeout_s < 0:
            raise ValueError("timeout_s must be >= 0")
        encoded = json.dumps(payload).encode("utf-8")
        if len(encoded) > self.capacity:
            raise ValueError(
                f"payload of {len(encoded)} bytes exceeds segment "
                f"capacity {self.capacity}")
        # Random high bits + monotonic counter; never reuse the sequence
        # currently in the header, so a stale response sitting in the
        # segment can never match this request.
        current_sequence = self._read_header()[4]
        while True:
            self._counter = (self._counter + 1) & 0xFFFFFFFF
            sequence = (secrets.randbits(32) << 32) | self._counter
            if sequence and sequence != current_sequence:
                break
        self._write_message(SHM_STATE_REQUEST, kind, sequence, encoded)
        deadline = time.monotonic() + timeout_s

        def check():
            _magic, _ver, state, _kind, seq, payload_len, _cap, _res = \
                self._read_header()
            if state not in (SHM_STATE_RESPONSE, SHM_STATE_ERROR):
                return None
            if seq != sequence:
                return None  # stale response: keep waiting
            if payload_len > self.capacity:
                return (SHM_STATE_ERROR,
                        {"error": f"response payload_len {payload_len} "
                                  f"exceeds capacity"})
            raw = bytes(self._mm[SHM_HEADER_BYTES:
                                  SHM_HEADER_BYTES + payload_len])
            again = self._read_header()
            if again[2] != state or again[4] != sequence:
                return None
            try:
                decoded = json.loads(raw.decode("utf-8")) if raw else {}
            except (ValueError, UnicodeDecodeError) as exc:
                return (SHM_STATE_ERROR,
                        {"error": f"invalid response payload: {exc}"})
            return (state, decoded)

        found = self._poll(deadline, check)
        if found is None:
            raise TimeoutError(
                f"no response on shared-memory segment within "
                f"{timeout_s:.3f}s (kind={kind})")
        state, decoded = found
        if state == SHM_STATE_ERROR:
            message = decoded.get("error", "unknown server error") \
                if isinstance(decoded, dict) else "unknown server error"
            raise RuntimeError(f"shared-memory handler error: {message}")
        return decoded

    # -- lifecycle ------------------------------------------------------------

    def close(self, unlink: bool = False) -> None:
        if self._closed:
            return
        self._closed = True
        try:
            self._mm.close()
        except Exception:
            pass
        try:
            self._file.close()
        except Exception:
            pass
        if unlink:
            try:
                os.unlink(self.path)
            except OSError:
                pass

    def __enter__(self):
        return self

    def __exit__(self, *exc):
        self.close()
        return False


# --------------------------------------------------------------------------
# Prefix-cache persistence
# --------------------------------------------------------------------------

_PREFIX_CACHE_MAGIC = "termed-prefix-cache"
_PREFIX_CACHE_VERSION = 1
_BYTES_MARKER = "__termed_bytes_b64__"


def _encode_cache_value(value):
    if isinstance(value, (bytes, bytearray, memoryview)):
        return {_BYTES_MARKER: base64.b64encode(bytes(value)).decode("ascii")}
    if isinstance(value, dict):
        return {str(k): _encode_cache_value(v) for k, v in value.items()}
    if isinstance(value, (list, tuple)):
        return [_encode_cache_value(v) for v in value]
    return value


def _decode_cache_value(value):
    if isinstance(value, dict):
        if set(value.keys()) == {_BYTES_MARKER}:
            return base64.b64decode(value[_BYTES_MARKER].encode("ascii"))
        return {k: _decode_cache_value(v) for k, v in value.items()}
    if isinstance(value, list):
        return [_decode_cache_value(v) for v in value]
    return value


def save_prefix_cache(path, entries: list[dict], model_id: str,
                      config_hash: str, max_bytes: int) -> dict:
    """Persist prefix-cache entries to ``path`` atomically.

    Format: one JSON header line (magic, version, model_id,
    config_hash, entry_count, payload_len, payload_sha256) followed by
    the payload: UTF-8 JSON of the entries with any bytes values
    (nested in dicts/lists) base64-encoded under a marker key. The
    file is written to a temp file in the same directory, fsynced,
    then renamed over ``path`` so a crash never leaves a torn cache.

    When the serialized cache exceeds ``max_bytes`` (values <= 0 mean
    unlimited), the oldest entries (front of the list) are dropped
    until it fits; if even an empty cache cannot fit, nothing is
    written. Unserializable entries also write nothing.

    Returns stats ``{written_bytes, dirty_pages, total_pages,
    entries_written, entries_dropped}``. ``dirty_pages`` counts
    4096-byte pages that differ from the previous file content
    (hash-diff fallback; identical re-save reports 0), ``total_pages``
    is the new file's page count. Never raises for I/O or
    serialization problems — check ``written_bytes``.
    """
    stats = {"written_bytes": 0, "dirty_pages": 0, "total_pages": 0,
             "entries_written": 0, "entries_dropped": 0}
    try:
        entries = list(entries)
    except TypeError:
        return stats
    kept = entries
    content = b""
    while True:
        try:
            payload = json.dumps(
                [_encode_cache_value(e) for e in kept],
                separators=(",", ":"), ensure_ascii=False,
            ).encode("utf-8")
        except (TypeError, ValueError):
            return stats
        header = {
            "magic": _PREFIX_CACHE_MAGIC,
            "version": _PREFIX_CACHE_VERSION,
            "model_id": model_id,
            "config_hash": config_hash,
            "entry_count": len(kept),
            "payload_len": len(payload),
            "payload_sha256": hashlib.sha256(payload).hexdigest(),
        }
        content = (json.dumps(header, separators=(",", ":")).encode("utf-8")
                   + b"\n" + payload)
        if max_bytes <= 0 or len(content) <= max_bytes or not kept:
            break
        kept = kept[1:]  # drop oldest until it fits
    if max_bytes > 0 and len(content) > max_bytes:
        return stats
    stats["entries_written"] = len(kept)
    stats["entries_dropped"] = len(entries) - len(kept)

    target = Path(path)
    previous = b""
    try:
        previous = target.read_bytes()
    except OSError:
        previous = b""
    stats["dirty_pages"] = len(dirty_pages(previous, content))
    stats["total_pages"] = (len(content) + 4095) // 4096
    try:
        target.parent.mkdir(parents=True, exist_ok=True)
        fd, tmp_name = tempfile.mkstemp(
            dir=str(target.parent), prefix=target.name + ".", suffix=".tmp")
        try:
            with os.fdopen(fd, "wb") as tmp:
                tmp.write(content)
                tmp.flush()
                os.fsync(tmp.fileno())
            os.replace(tmp_name, target)
        except Exception:
            try:
                os.unlink(tmp_name)
            except OSError:
                pass
            raise
        if os.name == "posix":  # make the rename itself durable
            try:
                dir_fd = os.open(str(target.parent), os.O_RDONLY)
                try:
                    os.fsync(dir_fd)
                finally:
                    os.close(dir_fd)
            except OSError:
                pass
    except OSError:
        return {"written_bytes": 0, "dirty_pages": 0, "total_pages": 0,
                "entries_written": 0, "entries_dropped": len(entries)}
    stats["written_bytes"] = len(content)
    return stats


def load_prefix_cache(path, model_id: str, config_hash: str,
                      max_bytes: int) -> list[dict] | None:
    """Load entries saved by save_prefix_cache.

    Returns None (never raises) when the file is missing, larger than
    ``max_bytes`` (values <= 0 mean unlimited), corrupt (bad header,
    truncated payload, checksum mismatch, invalid JSON), or was saved
    for a different model_id / config_hash.
    """
    try:
        content = Path(path).read_bytes()
    except OSError:
        return None
    if max_bytes > 0 and len(content) > max_bytes:
        return None
    try:
        header_line, separator, payload = content.partition(b"\n")
        if not separator:
            return None
        header = json.loads(header_line.decode("utf-8"))
        if header.get("magic") != _PREFIX_CACHE_MAGIC:
            return None
        if header.get("version") != _PREFIX_CACHE_VERSION:
            return None
        if header.get("model_id") != model_id:
            return None
        if header.get("config_hash") != config_hash:
            return None
        if header.get("payload_len") != len(payload):
            return None
        if header.get("payload_sha256") != hashlib.sha256(payload).hexdigest():
            return None
        entries = json.loads(payload.decode("utf-8"))
        if not isinstance(entries, list):
            return None
        if header.get("entry_count") != len(entries):
            return None
        decoded = [_decode_cache_value(e) for e in entries]
        if not all(isinstance(e, dict) for e in decoded):
            return None
        return decoded
    except Exception:
        return None


# --------------------------------------------------------------------------
# MemoryHacks
# --------------------------------------------------------------------------


class MemoryHacks:
    """Applies and tracks the memory hacks for one process.

    ``config`` is the memory sub-dict from the Rust config-json (or a
    whole config dict with it nested under ``"memory"``); missing keys
    fall back to DEFAULT_MEMORY_CONFIG. ``cache_dir`` is where shared-
    memory segments are created; when None, a ``termed-memory-cache``
    directory under the system temp dir is used lazily.
    """

    get_write_watch = staticmethod(get_write_watch)

    def __init__(self, config: dict | None = None,
                 cache_dir: str | Path | None = None):
        self.config = _merge_config(config)
        self.cache_dir = Path(cache_dir) if cache_dir is not None else None
        self._lock = threading.RLock()
        self._locked: list[dict] = []       # {address,length,label,ref,key}
        self._mmaps: list[tuple] = []       # (mmap, fileobj, path)
        self._arenas: set = set()
        self._pinned: set = set()
        self._shm_segments: list[tuple] = []  # (segment, unlink_on_shutdown)
        self._process_applied = False
        self._timer_begun_ms: int | None = None
        self._original_priority = None      # Windows priority class
        self._original_nice: int | None = None
        self._original_affinity = None      # POSIX cpu set
        self._cpu_sets_applied = False      # Windows default CPU sets
        self._numa_nodes: int | None = None
        self._numa_preferred_node: int | None = None
        self._numa_cpus: list[int] | None = None
        self._selected_cpus: list[int] = []
        self._max_locked_bytes = auto_lock_cap_bytes(
            _total_ram_bytes(), self.config["max_locked_mb"])
        self.status: dict[str, dict] = {}
        self._init_status()

    # -- status bookkeeping --------------------------------------------------

    def _requested(self, key: str) -> bool:
        if key == "timer_resolution":
            return self.config["timer_resolution_ms"] > 0
        return bool(self.config[key])

    def _init_status(self) -> None:
        admin = self.config["admin_opt_in"]
        ready = {
            "lock_weights": (
                f"ready: nothing locked yet (cap {self._max_locked_bytes} "
                f"bytes; locking over {SAFE_LOCK_BYTES} bytes total "
                f"{'is allowed by admin opt-in' if admin else 'requires admin opt-in'})"
            ),
            "large_pages": (
                "ready: large-page arena attempted on allocation "
                "(admin opt-in on)" if admin else
                f"{_SKIPPED_ADMIN}: large pages need privilege "
                f"(SeLockMemoryPrivilege / huge pages); arenas fall back "
                f"to normal pages"
            ),
            "mmap_weights": "ready: no weight file mapped yet",
            "shared_memory_ipc": "ready: no segment created yet",
            "p_core_pinning": "not applied yet: call apply_process_hacks()",
            "priority_boost": "not applied yet: call apply_process_hacks()",
            "timer_resolution": "not applied yet: call apply_process_hacks()",
            "numa_aware": "not detected yet: call apply_process_hacks()",
            "gpu_pinned_memory": (
                "not probed yet: CUDA runtime is loaded lazily on first "
                "pinned allocation"
            ),
            "prefetch": "ready: nothing prefetched yet",
            "protect_index_and_cache": (
                f"ready: nothing protected yet (lock cap "
                f"{self._max_locked_bytes} bytes; over {SAFE_LOCK_BYTES} "
                f"bytes total "
                f"{'is allowed by admin opt-in' if admin else 'requires admin opt-in'})"
            ),
        }
        for key in STATUS_KEYS:
            requested = self._requested(key)
            self.status[key] = {
                "requested": requested,
                "effective": False,
                "detail": ready[key] if requested else "disabled in config",
            }

    def _set_status(self, key: str, effective: bool, detail: str) -> None:
        entry = self.status[key]
        entry["effective"] = bool(effective) and entry["requested"]
        entry["detail"] = detail if entry["requested"] else "disabled in config"

    @property
    def locked_bytes(self) -> int:
        return sum(record["length"] for record in self._locked)

    def _has_locks(self, status_key: str) -> bool:
        """True when this specific hack currently holds locked bytes
        (another hack's locks must not make this one look effective)."""
        return any(record.get("key") == status_key for record in self._locked)

    @property
    def max_locked_bytes(self) -> int:
        return self._max_locked_bytes

    def status_dict(self) -> dict:
        """JSON-serializable status snapshot.

        Each hack's ``{requested, effective, detail}`` appears both at
        the top level under its key and nested under ``"hacks"``, plus
        ``locked_bytes``, ``max_locked_bytes``, ``admin_opt_in``,
        ``platform`` and the merged ``config``.
        """
        with self._lock:
            hacks = {key: dict(self.status[key]) for key in STATUS_KEYS}
            result = dict(hacks)
            result.update({
                "hacks": hacks,
                "locked_bytes": self.locked_bytes,
                "max_locked_bytes": self._max_locked_bytes,
                "admin_opt_in": bool(self.config["admin_opt_in"]),
                "platform": sys.platform,
                "config": dict(self.config),
            })
            return result

    # -- process hacks --------------------------------------------------------

    def apply_process_hacks(self) -> dict:
        """Apply p-core pinning, priority/EcoQoS, timer resolution and
        NUMA detection/affinity. Idempotent: a second call returns the
        current status without re-applying (so the timer period is
        begun exactly once and paired in shutdown()). Never raises."""
        with self._lock:
            if self._process_applied:
                return {k: dict(v) for k, v in self.status.items()}
            self._process_applied = True
            for step in (self._apply_numa, self._apply_p_core,
                         self._apply_priority, self._apply_timer):
                try:
                    step()
                except Exception as exc:  # belt and braces; steps self-report
                    key = {
                        "_apply_numa": "numa_aware",
                        "_apply_p_core": "p_core_pinning",
                        "_apply_priority": "priority_boost",
                        "_apply_timer": "timer_resolution",
                    }[step.__name__]
                    self._set_status(key, False, f"failed: {exc!r}")
            return {k: dict(v) for k, v in self.status.items()}

    def _detect_numa(self) -> None:
        """Populate NUMA node count / preferred node / node CPUs."""
        if self._numa_nodes is not None:
            return
        self._numa_nodes = 1
        self._numa_preferred_node = 0
        self._numa_cpus = None
        try:
            if _IS_WINDOWS:
                kernel32 = _kernel32()
                highest = ctypes.c_uint32(0)
                if kernel32.GetNumaHighestNodeNumber(ctypes.byref(highest)):
                    self._numa_nodes = int(highest.value) + 1
                if self._numa_nodes > 1:
                    processor = kernel32.GetCurrentProcessorNumber()
                    node = ctypes.c_uint16(0)
                    if processor < 256 and kernel32.GetNumaProcessorNode(
                            ctypes.c_ubyte(processor), ctypes.byref(node)):
                        self._numa_preferred_node = int(node.value)
            elif _IS_LINUX:
                node_dirs = sorted(Path("/sys/devices/system/node").glob("node[0-9]*"))
                nodes = [d for d in node_dirs if d.is_dir()]
                if nodes:
                    self._numa_nodes = len(nodes)
                if self._numa_nodes > 1:
                    preferred = 0
                    libc = _libc()
                    if hasattr(libc, "getcpu"):
                        cpu = ctypes.c_uint(0)
                        node = ctypes.c_uint(0)
                        if libc.getcpu(ctypes.byref(cpu),
                                       ctypes.byref(node), None) == 0:
                            preferred = int(node.value)
                    self._numa_preferred_node = preferred
                    cpulist = Path(
                        f"/sys/devices/system/node/node{preferred}/cpulist")
                    try:
                        self._numa_cpus = _parse_cpu_list(
                            cpulist.read_text(encoding="ascii"))
                    except OSError:
                        self._numa_cpus = None
        except Exception:
            self._numa_nodes = 1
            self._numa_preferred_node = 0
            self._numa_cpus = None

    def _apply_numa(self) -> None:
        if not self._requested("numa_aware"):
            return
        self._detect_numa()
        if self._numa_nodes is None or self._numa_nodes <= 1:
            self._set_status(
                "numa_aware", False,
                "not applicable: single NUMA node detected; no node "
                "placement needed")
            return
        detail = (
            f"{self._numa_nodes} NUMA nodes detected; arena allocations "
            f"prefer node {self._numa_preferred_node}")
        if self._numa_cpus:
            detail += f" (node CPUs {self._numa_cpus}); p-core selection " \
                      f"is intersected with the node when possible"
        self._set_status("numa_aware", True, detail)

    def _windows_topology(self) -> tuple[list[dict], dict]:
        """(topology, cpu->cpu-set-Id) from GetSystemCpuSetInformation.

        SYSTEM_CPU_SET_INFORMATION entries are walked by their Size
        field; the fields used sit at fixed offsets (Id@8, Group@12,
        LogicalProcessorIndex@14, CoreIndex@15, NumaNodeIndex@17,
        EfficiencyClass@18, AllFlags@19 with Parked in bit 0).
        Windows-only, unverified in the Linux sandbox.
        """
        kernel32 = _kernel32()
        returned = ctypes.c_uint32(0)
        kernel32.GetSystemCpuSetInformation(
            None, 0, ctypes.byref(returned),
            kernel32.GetCurrentProcess(), 0)
        size = returned.value
        if size == 0:
            return [], {}
        buffer = ctypes.create_string_buffer(size)
        if not kernel32.GetSystemCpuSetInformation(
                buffer, size, ctypes.byref(returned),
                kernel32.GetCurrentProcess(), 0):
            return [], {}
        raw = buffer.raw[:returned.value]
        topology: list[dict] = []
        id_by_cpu: dict[int, int] = {}
        offset = 0
        while offset + 20 <= len(raw):
            entry_size = struct.unpack_from("<I", raw, offset)[0]
            if entry_size < 20:
                break
            entry_type = struct.unpack_from("<I", raw, offset + 4)[0]
            if entry_type == 0:  # CpuSetInformation
                cpu_set_id = struct.unpack_from("<I", raw, offset + 8)[0]
                group = struct.unpack_from("<H", raw, offset + 12)[0]
                logical = raw[offset + 14]
                core = raw[offset + 15]
                efficiency = raw[offset + 18]
                parked = raw[offset + 19] & 0x01
                if not parked:
                    cpu = group * 64 + logical
                    topology.append({
                        "cpu": cpu,
                        "efficiency_class": efficiency,
                        "physical_id": group,
                        "core_id": core,
                    })
                    id_by_cpu[cpu] = cpu_set_id
            offset += entry_size
        return _normalize_topology(topology), id_by_cpu

    def _posix_topology(self) -> tuple[list[dict], str]:
        """(topology, source-note) from /sys, with an honest estimate
        fallback when sysfs topology is unavailable."""
        if _IS_LINUX:
            sysfs: dict = {}
            cpu_dirs = sorted(
                Path("/sys/devices/system/cpu").glob("cpu[0-9]*"),
                key=lambda p: int(p.name[3:]) if p.name[3:].isdigit() else 0)
            for cpu_dir in cpu_dirs:
                if not cpu_dir.name[3:].isdigit():
                    continue
                entry: dict = {}
                topo = cpu_dir / "topology"
                for name, key in (("physical_package_id", "physical_package_id"),
                                  ("core_id", "core_id")):
                    try:
                        entry[key] = int((topo / name).read_text(
                            encoding="ascii").strip())
                    except (OSError, ValueError):
                        pass
                try:
                    entry["cpu_capacity"] = int(
                        (cpu_dir / "cpu_capacity").read_text(
                            encoding="ascii").strip())
                except (OSError, ValueError):
                    pass
                if entry:
                    sysfs[int(cpu_dir.name[3:])] = entry
            if sysfs:
                return parse_linux_topology(sysfs), "/sys topology"
            try:
                cpuinfo = Path("/proc/cpuinfo").read_text(
                    encoding="utf-8", errors="replace")
                parsed = parse_linux_topology(cpuinfo)
                if parsed:
                    return parsed, "/proc/cpuinfo (no efficiency class)"
            except OSError:
                pass
        count = os.cpu_count() or 1
        estimated = [
            {"cpu": i, "efficiency_class": 0, "physical_id": 0,
             "core_id": i // 2}
            for i in range(count)
        ]
        return _normalize_topology(estimated), \
            "estimated SMT-2 layout from cpu_count (unverified)"

    def _apply_p_core(self) -> None:
        if not self._requested("p_core_pinning"):
            return
        if _IS_WINDOWS:
            self._apply_p_core_windows()
        elif hasattr(os, "sched_setaffinity"):
            self._apply_p_core_posix()
        else:
            self._set_status(
                "p_core_pinning", False,
                f"not applicable: no CPU affinity API on {sys.platform}")

    def _apply_p_core_windows(self) -> None:
        # Windows-only, unverified in the Linux sandbox.
        try:
            topology, id_by_cpu = self._windows_topology()
        except Exception as exc:
            self._set_status("p_core_pinning", False,
                             f"failed: cpu-set query error {exc!r} "
                             f"(Windows path unverified in sandbox)")
            return
        if not topology:
            self._set_status("p_core_pinning", False,
                             "failed: GetSystemCpuSetInformation returned "
                             "no CPU sets (Windows path unverified in sandbox)")
            return
        selected = select_p_core_mask(topology)
        if self._requested("numa_aware") and self._numa_cpus:
            on_node = [c for c in selected if c in self._numa_cpus]
            if on_node:
                selected = on_node
        self._selected_cpus = selected
        classes = {e["efficiency_class"] for e in topology}
        hybrid = len(classes) > 1
        kernel32 = _kernel32()
        ids = [id_by_cpu[c] for c in selected if c in id_by_cpu]
        applied = False
        detail = ""
        if ids:
            array = (ctypes.c_uint32 * len(ids))(*ids)
            if kernel32.SetProcessDefaultCpuSets(
                    kernel32.GetCurrentProcess(), array, len(ids)):
                applied = True
                self._cpu_sets_applied = True
                detail = (f"default CPU sets pinned to {len(ids)} "
                          f"{'performance' if hybrid else 'physical'} "
                          f"core(s) {selected} via SetProcessDefaultCpuSets "
                          f"(applies to new threads; Windows path "
                          f"unverified in sandbox)")
                # Also steer the current thread where the API exists.
                if hasattr(kernel32, "SetThreadSelectedCpuSets"):
                    if kernel32.SetThreadSelectedCpuSets(
                            kernel32.GetCurrentThread(), array, len(ids)):
                        detail += "; current thread selected via " \
                                  "SetThreadSelectedCpuSets"
            else:
                detail = (f"SetProcessDefaultCpuSets failed "
                          f"(error {ctypes.get_last_error()})")
        if not applied and selected and max(selected) < 64:
            # Affinity-mask fallback (single processor group only).
            mask = 0
            for cpu in selected:
                mask |= 1 << cpu
            kernel32.SetProcessAffinityMask.restype = ctypes.c_int32
            kernel32.SetProcessAffinityMask.argtypes = [
                ctypes.c_void_p, ctypes.c_size_t]
            if kernel32.SetProcessAffinityMask(
                    kernel32.GetCurrentProcess(), ctypes.c_size_t(mask)):
                applied = True
                detail = (f"affinity mask pinned to cores {selected} via "
                          f"SetProcessAffinityMask fallback (Windows path "
                          f"unverified in sandbox)")
        if not hybrid and applied:
            detail += "; no hybrid P/E topology detected, SMT siblings excluded"
        self._set_status("p_core_pinning", applied,
                         detail or "failed: no CPU sets selected")

    def _apply_p_core_posix(self) -> None:
        topology, source = self._posix_topology()
        if not topology:
            self._set_status("p_core_pinning", False,
                             "failed: no CPU topology detected")
            return
        selected = select_p_core_mask(topology)
        classes = {e["efficiency_class"] for e in topology}
        hybrid = len(classes) > 1
        try:
            current = set(os.sched_getaffinity(0))
        except (OSError, AttributeError):
            current = set()
        if current:
            allowed = [c for c in selected if c in current]
            if allowed:
                selected = allowed
        if self._requested("numa_aware") and self._numa_cpus:
            on_node = [c for c in selected if c in self._numa_cpus]
            if on_node:
                selected = on_node
        self._selected_cpus = selected
        if not selected:
            self._set_status("p_core_pinning", False,
                             "failed: no selectable physical cores")
            return
        if current and set(selected) == current:
            self._set_status(
                "p_core_pinning", True,
                f"affinity already covers exactly the {len(selected)} "
                f"selected physical core(s) {selected} ({source}); "
                f"already pinned, nothing to change")
            return
        try:
            self._original_affinity = current or None
            os.sched_setaffinity(0, set(selected))
        except OSError as exc:
            self._original_affinity = None
            self._set_status(
                "p_core_pinning", False,
                f"failed: sched_setaffinity({selected}) denied: {exc} "
                f"({source})")
            return
        kind = "performance" if hybrid else "physical"
        detail = (f"affinity pinned to {len(selected)} {kind} core(s) "
                  f"{selected} via sched_setaffinity ({source})")
        if not hybrid:
            detail += "; no hybrid P/E topology detected, SMT siblings excluded"
        self._set_status("p_core_pinning", True, detail)

    def _apply_priority(self) -> None:
        if not self._requested("priority_boost"):
            return
        if _IS_WINDOWS:
            self._apply_priority_windows()
        elif hasattr(os, "nice"):
            self._apply_priority_posix()
        else:
            self._set_status("priority_boost", False,
                             f"not applicable: no priority API on {sys.platform}")

    def _apply_priority_windows(self) -> None:
        # Windows-only, unverified in the Linux sandbox. HIGH is the
        # ceiling; realtime is never requested.
        kernel32 = _kernel32()
        process = kernel32.GetCurrentProcess()
        high_priority_class = 0x00000080
        above_normal_priority_class = 0x00008000
        self._original_priority = kernel32.GetPriorityClass(process) or None
        applied = ""
        if kernel32.SetPriorityClass(process, high_priority_class):
            applied = "HIGH_PRIORITY_CLASS"
        elif kernel32.SetPriorityClass(process, above_normal_priority_class):
            applied = "ABOVE_NORMAL_PRIORITY_CLASS (HIGH was denied)"
        # EcoQoS opt-out: ProcessPowerThrottling with the execution-speed
        # control bit set and state bit clear disables power throttling.
        ecoqos = "EcoQoS opt-out not attempted"

        class _PowerThrottlingState(ctypes.Structure):
            _fields_ = [("Version", ctypes.c_uint32),
                        ("ControlMask", ctypes.c_uint32),
                        ("StateMask", ctypes.c_uint32)]

        state = _PowerThrottlingState(Version=1, ControlMask=0x1, StateMask=0)
        process_power_throttling = 4
        if kernel32.SetProcessInformation(
                process, process_power_throttling, ctypes.byref(state),
                ctypes.sizeof(state)):
            ecoqos = "EcoQoS power throttling disabled via SetProcessInformation"
        else:
            ecoqos = (f"EcoQoS opt-out failed "
                      f"(error {ctypes.get_last_error()})")
        if applied:
            self._set_status(
                "priority_boost", True,
                f"priority class raised to {applied} (never realtime); "
                f"{ecoqos} (Windows path unverified in sandbox)")
        else:
            self._set_status(
                "priority_boost", False,
                f"failed: SetPriorityClass denied "
                f"(error {ctypes.get_last_error()}); {ecoqos} "
                f"(Windows path unverified in sandbox)")

    def _apply_priority_posix(self) -> None:
        if not self.config["admin_opt_in"]:
            self._set_status(
                "priority_boost", False,
                f"{_SKIPPED_ADMIN}: POSIX nice(-5) needs privilege, so it "
                f"is not attempted without admin opt-in")
            return
        try:
            current = os.nice(0)
            self._original_nice = current
            if current <= -5:
                self._set_status(
                    "priority_boost", True,
                    f"nice value already {current} (<= -5); nothing to do")
                return
            new_value = os.nice(-5 - current)
            self._set_status(
                "priority_boost", True,
                f"nice value lowered {current} -> {new_value} "
                f"(admin opt-in on)")
        except (OSError, PermissionError) as exc:
            self._set_status(
                "priority_boost", False,
                f"failed: nice(-5) denied despite admin opt-in "
                f"(process lacks privilege): {exc}")

    def _apply_timer(self) -> None:
        if not self._requested("timer_resolution"):
            return
        ms = self.config["timer_resolution_ms"]
        if _IS_WINDOWS:
            # Windows-only, unverified in the Linux sandbox.
            result = _winmm().timeBeginPeriod(ms)
            if result == 0:  # TIMERR_NOERROR
                self._timer_begun_ms = ms
                self._set_status(
                    "timer_resolution", True,
                    f"timeBeginPeriod({ms}ms) active; paired with "
                    f"timeEndPeriod in shutdown() (Windows path "
                    f"unverified in sandbox)")
            else:
                self._set_status(
                    "timer_resolution", False,
                    f"failed: timeBeginPeriod({ms}ms) returned {result} "
                    f"(Windows path unverified in sandbox)")
        else:
            self._set_status(
                "timer_resolution", False,
                f"not applicable on POSIX: no timer-resolution API is "
                f"needed for {ms}ms sleeps; nothing begun")

    # -- locking ---------------------------------------------------------------

    def _lock_region_internal(self, address: int, length: int, label: str,
                              status_key: str, ref=None) -> dict | None:
        """Cap- and admin-gate-checked lock. Returns the lock record or
        None; updates ``status_key`` either way. Caller holds the lock
        and has already checked that the hack is requested."""
        if not address or length <= 0:
            self._set_status(status_key, self._has_locks(status_key),
                             f"refused: invalid region address={address} "
                             f"length={length} ({label or 'unlabeled'})")
            return None
        aligned_start = address - (address % _PAGE_SIZE)
        aligned_end = address + length
        aligned_end += (-aligned_end) % _PAGE_SIZE
        aligned_length = aligned_end - aligned_start
        if self.locked_bytes + aligned_length > self._max_locked_bytes:
            self._set_status(
                status_key, self._has_locks(status_key),
                f"refused: locking {aligned_length} more bytes would "
                f"exceed the lock cap ({self.locked_bytes} locked + "
                f"{aligned_length} > cap {self._max_locked_bytes}); "
                f"raise max_locked_mb to allow it ({label or 'unlabeled'})")
            return None
        if (self.locked_bytes + aligned_length > SAFE_LOCK_BYTES
                and not self.config["admin_opt_in"]):
            self._set_status(
                status_key, self._has_locks(status_key),
                f"{_SKIPPED_ADMIN}: locking over {SAFE_LOCK_BYTES} bytes "
                f"total requires admin opt-in "
                f"({self.locked_bytes} locked + {aligned_length} requested; "
                f"{label or 'unlabeled'})")
            return None
        ok, detail = self._os_lock(aligned_start, aligned_length)
        if not ok:
            self._set_status(status_key, self._has_locks(status_key),
                             f"failed: {detail} ({label or 'unlabeled'})")
            return None
        record = {"address": aligned_start, "length": aligned_length,
                  "label": label, "ref": ref, "key": status_key}
        self._locked.append(record)
        self._set_status(
            status_key, True,
            f"locked {self.locked_bytes} byte(s) total in RAM "
            f"(cap {self._max_locked_bytes}); latest: {detail} "
            f"({label or 'unlabeled'})")
        return record

    def _os_lock(self, address: int, length: int) -> tuple[bool, str]:
        if _IS_WINDOWS:
            return self._os_lock_windows(address, length)
        return self._os_lock_posix(address, length)

    def _os_lock_windows(self, address: int, length: int) -> tuple[bool, str]:
        # Windows-only, unverified in the Linux sandbox.
        kernel32 = _kernel32()
        if self.config["admin_opt_in"]:
            _enable_windows_privilege("SeIncreaseWorkingSetPrivilege")
        # VirtualLock only succeeds within the working-set quota, so
        # raise the quota first (best effort).
        process = kernel32.GetCurrentProcess()
        min_size = ctypes.c_size_t(0)
        max_size = ctypes.c_size_t(0)
        flags = ctypes.c_uint32(0)
        if kernel32.GetProcessWorkingSetSizeEx(
                process, ctypes.byref(min_size), ctypes.byref(max_size),
                ctypes.byref(flags)):
            needed = self.locked_bytes + length + 64 * 1024 * 1024
            new_min = max(min_size.value, needed)
            new_max = max(max_size.value, new_min)
            quota_hardws_min_enable = 0x1
            quota_hardws_max_enable = 0x4
            kernel32.SetProcessWorkingSetSizeEx(
                process, ctypes.c_size_t(new_min), ctypes.c_size_t(new_max),
                flags.value | quota_hardws_min_enable | quota_hardws_max_enable)
        if kernel32.VirtualLock(ctypes.c_void_p(address),
                                ctypes.c_size_t(length)):
            return True, f"VirtualLock({length} bytes)"
        return False, (f"VirtualLock({length} bytes) failed "
                       f"(error {ctypes.get_last_error()})")

    def _os_lock_posix(self, address: int, length: int) -> tuple[bool, str]:
        if self.config["admin_opt_in"]:
            # Best effort: raise the soft memlock limit toward the cap.
            try:
                import resource

                soft, hard = resource.getrlimit(resource.RLIMIT_MEMLOCK)
                wanted = min(self._max_locked_bytes,
                             hard if hard != resource.RLIM_INFINITY
                             else self._max_locked_bytes)
                if soft != resource.RLIM_INFINITY and soft < wanted:
                    resource.setrlimit(resource.RLIMIT_MEMLOCK,
                                       (wanted, hard))
            except Exception:
                pass
        libc = _libc()
        if not hasattr(libc, "mlock"):
            return False, "mlock is not available in libc"
        ctypes.set_errno(0)
        if libc.mlock(ctypes.c_void_p(address), ctypes.c_size_t(length)) == 0:
            return True, f"mlock({length} bytes)"
        err = ctypes.get_errno()
        return False, f"mlock({length} bytes) failed: {os.strerror(err)} (errno {err})"

    def _os_unlock(self, address: int, length: int) -> None:
        try:
            if _IS_WINDOWS:
                _kernel32().VirtualUnlock(ctypes.c_void_p(address),
                                          ctypes.c_size_t(length))
            else:
                libc = _libc()
                if hasattr(libc, "munlock"):
                    libc.munlock(ctypes.c_void_p(address),
                                 ctypes.c_size_t(length))
        except Exception:
            pass

    def lock_region(self, address: int, length: int, label: str = "") -> bool:
        """Lock a raw memory region in RAM, subject to the lock cap and
        the admin gate (>64 MiB total locked needs admin opt-in). The
        region is page-aligned outward for the OS call and the aligned
        length counts against the cap. Never raises."""
        with self._lock:
            if not self._requested("lock_weights"):
                return False
            try:
                return self._lock_region_internal(
                    int(address), int(length), label, "lock_weights") is not None
            except Exception as exc:
                self._set_status("lock_weights", self._has_locks("lock_weights"),
                                 f"failed: {exc!r} ({label or 'unlabeled'})")
                return False

    def lock_buffer(self, buf, label: str = "") -> bool:
        """Lock a numpy array / bytes-like / mmap buffer in RAM.

        A reference to ``buf`` is held until shutdown so the memory
        cannot be freed while locked. Same cap/admin rules as
        lock_region. Never raises."""
        with self._lock:
            if not self._requested("lock_weights"):
                return False
            found = _buffer_address_len(buf)
            if found is None:
                self._set_status(
                    "lock_weights", self._has_locks("lock_weights"),
                    f"refused: cannot take the address of buffer "
                    f"({label or 'unlabeled'}); need a contiguous numpy "
                    f"array, bytes-like object, or mmap")
                return False
            address, length = found
            return self._lock_region_internal(
                address, length, label, "lock_weights", ref=buf) is not None

    def protect_buffers(self, buffers: list, label: str = "") -> bool:
        """Hack 10: lock index / KV / prefix-cache buffers in RAM.

        All-or-nothing: if any buffer cannot be locked (cap, admin
        gate, OS refusal), the ones locked by this call are unlocked
        again and False is returned. Never raises."""
        with self._lock:
            if not self._requested("protect_index_and_cache"):
                return False
            if not buffers:
                self._set_status("protect_index_and_cache",
                                 self._has_locks("protect_index_and_cache"),
                                 "refused: no buffers given")
                return False
            records: list[dict] = []
            for buf in buffers:
                found = _buffer_address_len(buf)
                if found is None:
                    for record in records:
                        self._unlock_record(record)
                    self._set_status(
                        "protect_index_and_cache",
                        self._has_locks("protect_index_and_cache"),
                        f"refused: cannot take the address of a buffer "
                        f"({label or 'unlabeled'}); rolled back "
                        f"{len(records)} lock(s)")
                    return False
                address, length = found
                record = self._lock_region_internal(
                    address, length, label, "protect_index_and_cache", ref=buf)
                if record is None:
                    for done in records:
                        self._unlock_record(done)
                    return False
                records.append(record)
            return True

    def _unlock_record(self, record: dict) -> None:
        self._os_unlock(record["address"], record["length"])
        if record in self._locked:
            self._locked.remove(record)

    # -- mmap + prefetch ---------------------------------------------------------

    def mmap_file(self, path) -> mmap.mmap | None:
        """Memory-map a file read-only and register it for prefetch /
        locking / shutdown cleanup. Returns None when mmap_weights is
        disabled or the file cannot be mapped. Never raises."""
        with self._lock:
            if not self._requested("mmap_weights"):
                return None
            try:
                fileobj = open(path, "rb")
            except OSError as exc:
                self._set_status("mmap_weights", bool(self._mmaps),
                                 f"failed: cannot open {path}: {exc}")
                return None
            try:
                size = os.fstat(fileobj.fileno()).st_size
                if size <= 0:
                    fileobj.close()
                    self._set_status("mmap_weights", bool(self._mmaps),
                                     f"failed: {path} is empty, nothing to map")
                    return None
                mm = mmap.mmap(fileobj.fileno(), size, access=mmap.ACCESS_READ)
            except (OSError, ValueError) as exc:
                fileobj.close()
                self._set_status("mmap_weights", bool(self._mmaps),
                                 f"failed: cannot mmap {path}: {exc}")
                return None
            self._mmaps.append((mm, fileobj, str(path)))
            self._set_status(
                "mmap_weights", True,
                f"{len(self._mmaps)} file(s) memory-mapped read-only; "
                f"latest {path} ({size} bytes)")
            if self._requested("prefetch"):
                found = _buffer_address_len(mm)
                if found is not None:
                    self.prefetch_region(found[0], found[1])
            return mm

    def prefetch_path(self, path) -> bool:
        """Pull a file into the page cache (fadvise WILLNEED where
        available, plus a sequential read so the pages really land).
        Never raises."""
        with self._lock:
            if not self._requested("prefetch"):
                return False
            try:
                total = 0
                with open(path, "rb") as fileobj:
                    if hasattr(os, "posix_fadvise") and hasattr(
                            os, "POSIX_FADV_WILLNEED"):
                        try:
                            os.posix_fadvise(fileobj.fileno(), 0, 0,
                                             os.POSIX_FADV_WILLNEED)
                        except OSError:
                            pass
                    while True:
                        chunk = fileobj.read(1024 * 1024)
                        if not chunk:
                            break
                        total += len(chunk)
            except OSError as exc:
                self._set_status("prefetch", False,
                                 f"failed: cannot prefetch {path}: {exc}")
                return False
            self._set_status("prefetch", True,
                             f"prefetched {total} byte(s) of {path} into "
                             f"the page cache")
            return True

    def prefetch_region(self, address: int, length: int) -> bool:
        """Prefetch a memory region: PrefetchVirtualMemory on Windows,
        madvise(MADV_WILLNEED) on POSIX. Never raises."""
        with self._lock:
            if not self._requested("prefetch"):
                return False
            if not address or length <= 0:
                self._set_status("prefetch", False,
                                 f"refused: invalid region address={address} "
                                 f"length={length}")
                return False
            try:
                if _IS_WINDOWS:
                    return self._prefetch_region_windows(address, length)
                return self._prefetch_region_posix(address, length)
            except Exception as exc:
                self._set_status("prefetch", False, f"failed: {exc!r}")
                return False

    def _prefetch_region_windows(self, address: int, length: int) -> bool:
        # Windows-only, unverified in the Linux sandbox.
        class _MemoryRangeEntry(ctypes.Structure):
            _fields_ = [("VirtualAddress", ctypes.c_void_p),
                        ("NumberOfBytes", ctypes.c_size_t)]

        entry = _MemoryRangeEntry(ctypes.c_void_p(address),
                                  ctypes.c_size_t(length))
        kernel32 = _kernel32()
        if kernel32.PrefetchVirtualMemory(
                kernel32.GetCurrentProcess(), ctypes.c_size_t(1),
                ctypes.byref(entry), 0):
            self._set_status(
                "prefetch", True,
                f"PrefetchVirtualMemory({length} bytes) issued "
                f"(Windows path unverified in sandbox)")
            return True
        self._set_status(
            "prefetch", False,
            f"failed: PrefetchVirtualMemory({length} bytes) error "
            f"{ctypes.get_last_error()} (Windows path unverified in sandbox)")
        return False

    def _prefetch_region_posix(self, address: int, length: int) -> bool:
        libc = _libc()
        if not hasattr(libc, "madvise"):
            self._set_status("prefetch", False,
                             "failed: madvise is not available in libc")
            return False
        aligned_start = address - (address % _PAGE_SIZE)
        aligned_length = (address + length) - aligned_start
        aligned_length += (-aligned_length) % _PAGE_SIZE
        madv_willneed = 3  # Linux and Darwin agree on MADV_WILLNEED=3
        ctypes.set_errno(0)
        if libc.madvise(ctypes.c_void_p(aligned_start),
                        ctypes.c_size_t(aligned_length),
                        ctypes.c_int(madv_willneed)) == 0:
            self._set_status(
                "prefetch", True,
                f"madvise(MADV_WILLNEED, {aligned_length} bytes) issued")
            return True
        err = ctypes.get_errno()
        self._set_status(
            "prefetch", False,
            f"failed: madvise(MADV_WILLNEED) {os.strerror(err)} (errno {err})")
        return False

    # -- arena -------------------------------------------------------------------

    def arena_alloc(self, nbytes: int, label: str = "") -> ArenaBuffer | None:
        """Allocate an arena buffer, large-page backed when possible.

        Large pages are admin-gated: with admin opt-in off they are not
        even attempted (status says so) and a normal-page arena is
        returned with ``large_pages=False``. With opt-in on, Windows
        tries VirtualAlloc(MEM_LARGE_PAGES) after enabling
        SeLockMemoryPrivilege, Linux tries MAP_HUGETLB; both fall back
        to normal pages (normal Windows arenas carry MEM_WRITE_WATCH
        for get_write_watch; Linux arenas get MADV_HUGEPAGE so
        transparent huge pages can still apply). When numa_aware and
        multiple nodes exist, placement prefers the current node
        (VirtualAllocExNuma / mbind, best-effort). Returns None only
        when even the fallback allocation fails. Never raises."""
        with self._lock:
            if nbytes is None or int(nbytes) <= 0:
                return None
            nbytes = int(nbytes)
            if self._requested("numa_aware"):
                self._detect_numa()
            try:
                if _IS_WINDOWS:
                    arena = self._arena_alloc_windows(nbytes, label)
                else:
                    arena = self._arena_alloc_posix(nbytes, label)
            except Exception as exc:
                if self._requested("large_pages"):
                    self._set_status("large_pages", False,
                                     f"failed: arena allocation error {exc!r} "
                                     f"({label or 'unlabeled'})")
                return None
            if arena is not None:
                self._arenas.add(arena)
            return arena

    def _arena_alloc_windows(self, nbytes: int,
                             label: str) -> ArenaBuffer | None:
        # Windows-only, unverified in the Linux sandbox.
        kernel32 = _kernel32()
        process = kernel32.GetCurrentProcess()
        mem_commit, mem_reserve = 0x1000, 0x2000
        mem_large_pages, mem_write_watch, mem_release = \
            0x20000000, 0x00200000, 0x8000
        page_readwrite = 0x04
        want_large = self._requested("large_pages")
        admin = self.config["admin_opt_in"]
        numa_node = None
        if (self._requested("numa_aware") and self._numa_nodes
                and self._numa_nodes > 1):
            numa_node = self._numa_preferred_node

        def alloc(size: int, flags: int):
            if numa_node is not None:
                address = kernel32.VirtualAllocExNuma(
                    process, None, ctypes.c_size_t(size), flags,
                    page_readwrite, ctypes.c_uint32(numa_node))
                if address:
                    return address
            return kernel32.VirtualAlloc(
                None, ctypes.c_size_t(size), flags, page_readwrite)

        def make(address: int, size: int, large: bool) -> ArenaBuffer:
            def closer(addr=address):
                kernel32.VirtualFree(ctypes.c_void_p(addr),
                                     ctypes.c_size_t(0), mem_release)
                self._arenas.discard(arena)
            arena = ArenaBuffer(address, size, large, closer, label)
            return arena

        if want_large and admin:
            _enable_windows_privilege("SeLockMemoryPrivilege")
            large_minimum = kernel32.GetLargePageMinimum()
            if large_minimum:
                size = ((nbytes + large_minimum - 1) // large_minimum) \
                    * large_minimum
                address = alloc(size, mem_reserve | mem_commit | mem_large_pages)
                if address:
                    self._set_status(
                        "large_pages", True,
                        f"large-page arena of {size} bytes allocated "
                        f"(page size {large_minimum}"
                        f"{f', NUMA node {numa_node}' if numa_node is not None else ''}; "
                        f"Windows path unverified in sandbox) "
                        f"({label or 'unlabeled'})")
                    return make(int(address), size, True)
                fallback_note = (
                    f"fallback: VirtualAlloc(MEM_LARGE_PAGES) failed "
                    f"(error {ctypes.get_last_error()}); normal-page arena "
                    f"allocated, large_pages not in effect")
            else:
                fallback_note = ("fallback: GetLargePageMinimum returned 0 "
                                 "(large pages unsupported); normal-page "
                                 "arena allocated")
        elif want_large and not admin:
            fallback_note = (
                f"{_SKIPPED_ADMIN}: large pages not attempted; "
                f"normal-page arena allocated")
        else:
            fallback_note = None

        size = ((nbytes + _PAGE_SIZE - 1) // _PAGE_SIZE) * _PAGE_SIZE
        address = alloc(size, mem_reserve | mem_commit | mem_write_watch)
        if not address:
            # MEM_WRITE_WATCH can be refused on some configurations.
            address = alloc(size, mem_reserve | mem_commit)
        if not address:
            if want_large:
                self._set_status(
                    "large_pages", False,
                    f"failed: VirtualAlloc({size} bytes) error "
                    f"{ctypes.get_last_error()} (Windows path unverified "
                    f"in sandbox) ({label or 'unlabeled'})")
            return None
        if want_large and fallback_note:
            self._set_status("large_pages", False,
                             f"{fallback_note} (Windows path unverified in "
                             f"sandbox) ({label or 'unlabeled'})")
        return make(int(address), size, False)

    def _arena_alloc_posix(self, nbytes: int,
                           label: str) -> ArenaBuffer | None:
        want_large = self._requested("large_pages")
        admin = self.config["admin_opt_in"]
        map_private = getattr(mmap, "MAP_PRIVATE", 0x02)
        map_anonymous = getattr(mmap, "MAP_ANONYMOUS",
                                getattr(mmap, "MAP_ANON", 0x20))
        prot = mmap.PROT_READ | mmap.PROT_WRITE
        fallback_note = None

        def make(mm: mmap.mmap, size: int, large: bool) -> ArenaBuffer:
            found = _buffer_address_len(mm)
            address = found[0] if found else 0

            def closer(mapping=mm):
                try:
                    mapping.close()
                except Exception:
                    pass
                self._arenas.discard(arena)

            arena = ArenaBuffer(address, size, large, closer, label)
            # Keep the mmap alive for the arena's lifetime.
            arena._mapping = mm  # type: ignore[attr-defined]
            self._maybe_mbind(address, size)
            return arena

        if want_large and admin and _IS_LINUX:
            huge_2mb = 2 * 1024 * 1024
            size = ((nbytes + huge_2mb - 1) // huge_2mb) * huge_2mb
            map_hugetlb = 0x40000
            try:
                mm = mmap.mmap(-1, size,
                               flags=map_private | map_anonymous | map_hugetlb,
                               prot=prot)
                self._set_status(
                    "large_pages", True,
                    f"huge-page arena of {size} bytes allocated via "
                    f"MAP_HUGETLB ({label or 'unlabeled'})")
                return make(mm, size, True)
            except (OSError, ValueError) as exc:
                fallback_note = (
                    f"fallback: MAP_HUGETLB arena failed ({exc}); no "
                    f"reserved huge pages, normal-page arena allocated "
                    f"with MADV_HUGEPAGE for transparent huge pages")
        elif want_large and not admin:
            fallback_note = (
                f"{_SKIPPED_ADMIN}: huge pages not attempted; "
                f"normal-page arena allocated")
        elif want_large and admin and not _IS_LINUX:
            fallback_note = (
                f"fallback: no huge-page arena API on {sys.platform}; "
                f"normal-page arena allocated")

        size = ((nbytes + _PAGE_SIZE - 1) // _PAGE_SIZE) * _PAGE_SIZE
        try:
            mm = mmap.mmap(-1, size, flags=map_private | map_anonymous,
                           prot=prot)
        except (OSError, ValueError) as exc:
            if want_large:
                self._set_status("large_pages", False,
                                 f"failed: anonymous mmap({size} bytes): "
                                 f"{exc} ({label or 'unlabeled'})")
            return None
        arena = make(mm, size, False)
        if _IS_LINUX:
            # Transparent huge pages may still back this arena; that is
            # not claimed as large_pages, it is only a hint.
            try:
                libc = _libc()
                if hasattr(libc, "madvise"):
                    madv_hugepage = 14
                    libc.madvise(ctypes.c_void_p(arena.address),
                                 ctypes.c_size_t(size),
                                 ctypes.c_int(madv_hugepage))
            except Exception:
                pass
        if want_large and fallback_note:
            self._set_status("large_pages", False,
                             f"{fallback_note} ({label or 'unlabeled'})")
        return arena

    def _maybe_mbind(self, address: int, size: int) -> None:
        """Best-effort NUMA placement for a POSIX arena (Linux mbind)."""
        if not _IS_LINUX or not address:
            return
        if not self._requested("numa_aware"):
            return
        if not self._numa_nodes or self._numa_nodes <= 1:
            return
        try:
            libc = _libc()
            if not hasattr(libc, "mbind"):
                return
            node = self._numa_preferred_node or 0
            mask_bits = max(64, self._numa_nodes)
            mask = (ctypes.c_ulong * ((mask_bits + 63) // 64))()
            mask[node // 64] = 1 << (node % 64)
            mpol_preferred = 1
            libc.mbind(ctypes.c_void_p(address), ctypes.c_size_t(size),
                       ctypes.c_int(mpol_preferred), mask,
                       ctypes.c_size_t(mask_bits), ctypes.c_uint(0))
        except Exception:
            pass

    # -- GPU pinned memory ---------------------------------------------------------

    def gpu_pinned_alloc(self, nbytes: int) -> PinnedBuffer | None:
        """Allocate CUDA pinned host memory via cudaHostAlloc (ctypes).

        Returns None with an honest status when the CUDA runtime is not
        loadable or the allocation fails — DirectML / no-CUDA setups do
        not get pinned memory and are never reported as if they did.
        Never raises."""
        with self._lock:
            if not self._requested("gpu_pinned_memory"):
                return None
            if nbytes is None or int(nbytes) <= 0:
                return None
            nbytes = int(nbytes)
            cudart = self._load_cudart()
            if cudart is None:
                self._set_status(
                    "gpu_pinned_memory", False,
                    "unavailable: CUDA runtime (cudart) is not loadable "
                    "on this machine; DirectML/no-CUDA memory is not "
                    "pinned, returning None")
                return None
            try:
                cudart.cudaHostAlloc.restype = ctypes.c_int
                cudart.cudaHostAlloc.argtypes = [
                    ctypes.POINTER(ctypes.c_void_p), ctypes.c_size_t,
                    ctypes.c_uint]
                cudart.cudaFreeHost.restype = ctypes.c_int
                cudart.cudaFreeHost.argtypes = [ctypes.c_void_p]
                pointer = ctypes.c_void_p()
                cuda_host_alloc_default = 0
                result = cudart.cudaHostAlloc(
                    ctypes.byref(pointer), ctypes.c_size_t(nbytes),
                    ctypes.c_uint(cuda_host_alloc_default))
                if result != 0 or not pointer.value:
                    detail = f"cudaHostAlloc({nbytes} bytes) failed " \
                             f"(cuda error {result})"
                    message = self._cuda_error_string(cudart, result)
                    if message:
                        detail += f": {message}"
                    detail += "; memory is not pinned, returning None"
                    self._set_status("gpu_pinned_memory", False, detail)
                    return None
            except Exception as exc:
                self._set_status(
                    "gpu_pinned_memory", False,
                    f"failed: cudaHostAlloc raised {exc!r}; memory is "
                    f"not pinned, returning None")
                return None

            def closer(ptr=pointer.value, runtime=cudart):
                try:
                    runtime.cudaFreeHost(ctypes.c_void_p(ptr))
                except Exception:
                    pass
                self._pinned.discard(pinned)

            pinned = PinnedBuffer(int(pointer.value), nbytes, closer)
            self._pinned.add(pinned)
            self._set_status(
                "gpu_pinned_memory", True,
                f"CUDA pinned host buffer of {nbytes} bytes allocated "
                f"via cudaHostAlloc")
            return pinned

    @staticmethod
    def _load_cudart():
        if _IS_WINDOWS:
            names = [f"cudart64_{major}.dll" for major in (13, 12, 11, 10)]
        elif sys.platform == "darwin":
            names = ["libcudart.dylib"]
        else:
            names = ["libcudart.so", "libcudart.so.13", "libcudart.so.12",
                     "libcudart.so.11.0", "libcudart.so.11"]
        for name in names:
            try:
                return ctypes.CDLL(name)
            except OSError:
                continue
        return None

    @staticmethod
    def _cuda_error_string(cudart, code: int) -> str:
        try:
            cudart.cudaGetErrorString.restype = ctypes.c_char_p
            cudart.cudaGetErrorString.argtypes = [ctypes.c_int]
            raw = cudart.cudaGetErrorString(code)
            return raw.decode("utf-8", "replace") if raw else ""
        except Exception:
            return ""

    # -- shared-memory segment -------------------------------------------------------

    def _segment_dir(self) -> Path:
        if self.cache_dir is not None:
            return self.cache_dir
        return Path(tempfile.gettempdir()) / "termed-memory-cache"

    def create_shm_segment(self) -> ShmSegment | None:
        """Create a shared-memory IPC segment in cache_dir and track it
        for shutdown (closed and unlinked there). Returns None when
        shared_memory_ipc is disabled or creation fails. Never raises."""
        with self._lock:
            if not self._requested("shared_memory_ipc"):
                return None
            try:
                segment = ShmSegment.create(self._segment_dir())
            except OSError as exc:
                self._set_status("shared_memory_ipc", False,
                                 f"failed: cannot create segment in "
                                 f"{self._segment_dir()}: {exc}")
                return None
            self._shm_segments.append((segment, True))
            self._set_status(
                "shared_memory_ipc", True,
                f"segment {segment.path} ({SHM_SEGMENT_BYTES} bytes, "
                f"payload capacity {segment.capacity})")
            return segment

    def register_shm(self, segment: ShmSegment) -> None:
        """Track an externally created segment for shutdown cleanup
        (closed there, not unlinked)."""
        with self._lock:
            self._shm_segments.append((segment, False))
            if self._requested("shared_memory_ipc"):
                self._set_status(
                    "shared_memory_ipc", True,
                    f"segment {segment.path} registered for shutdown")

    # -- shutdown ----------------------------------------------------------------------

    def shutdown(self) -> None:
        """Release everything: pair timeEndPeriod, restore priority /
        affinity, unlock all locked regions, close arenas, pinned
        buffers, mmaps and shared-memory segments. Idempotent, and the
        instance can be reused afterwards (apply_process_hacks will
        re-apply). Never raises."""
        with self._lock:
            if self._timer_begun_ms is not None:
                try:
                    _winmm().timeEndPeriod(self._timer_begun_ms)
                except Exception:
                    pass
                self._timer_begun_ms = None
                self._set_status("timer_resolution", False,
                                 "released at shutdown: timeEndPeriod "
                                 "paired with the earlier timeBeginPeriod")
            if _IS_WINDOWS and self._original_priority:
                try:
                    _kernel32().SetPriorityClass(
                        _kernel32().GetCurrentProcess(),
                        self._original_priority)
                except Exception:
                    pass
                self._original_priority = None
            if self._original_nice is not None:
                try:
                    current = os.nice(0)
                    if current < self._original_nice:
                        os.nice(self._original_nice - current)
                except Exception:
                    pass
                self._original_nice = None
            if self._cpu_sets_applied:
                try:
                    # NULL/0 clears the process default CPU sets.
                    _kernel32().SetProcessDefaultCpuSets(
                        _kernel32().GetCurrentProcess(), None, 0)
                except Exception:
                    pass
                self._cpu_sets_applied = False
            if self._original_affinity:
                try:
                    os.sched_setaffinity(0, self._original_affinity)
                except Exception:
                    pass
                self._original_affinity = None

            for record in reversed(self._locked):
                self._os_unlock(record["address"], record["length"])
            had_locks = bool(self._locked)
            self._locked = []
            for pinned in list(self._pinned):
                pinned.close()
            self._pinned = set()
            for arena in list(self._arenas):
                arena.close()
            self._arenas = set()
            for mm, fileobj, _path in self._mmaps:
                try:
                    mm.close()
                except Exception:
                    pass
                try:
                    fileobj.close()
                except Exception:
                    pass
            had_mmaps = bool(self._mmaps)
            self._mmaps = []
            for segment, unlink in self._shm_segments:
                segment.close(unlink=unlink)
            had_shm = bool(self._shm_segments)
            self._shm_segments = []

            self._process_applied = False
            if had_locks:
                for key in ("lock_weights", "protect_index_and_cache"):
                    if self.status[key]["effective"]:
                        self._set_status(key, False,
                                         "released at shutdown: all "
                                         "regions unlocked")
            if had_mmaps and self.status["mmap_weights"]["effective"]:
                self._set_status("mmap_weights", False,
                                 "released at shutdown: mappings closed")
            if had_shm and self.status["shared_memory_ipc"]["effective"]:
                self._set_status("shared_memory_ipc", False,
                                 "released at shutdown: segment closed")
            for key in ("p_core_pinning", "priority_boost", "numa_aware",
                        "large_pages", "gpu_pinned_memory"):
                if self.status[key]["effective"]:
                    self._set_status(key, False,
                                     "released at shutdown")
