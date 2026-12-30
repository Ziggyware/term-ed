"""Tests for local_inference/memory_hacks.py.

Run:  python -m unittest discover -s local_inference/tests
      (also runnable under pytest; no pytest dependency)

Sandbox-honest assertions: where success depends on privileges or
hardware (mlock, CUDA, affinity), tests assert the status *shape* and
the deterministic refusals (cap, admin gate), not success.
"""

import ctypes
import json
import mmap
import os
import re
import stat
import struct
import sys
import tempfile
import threading
import time
import unittest
from pathlib import Path

sys.path.insert(0, os.path.dirname(os.path.dirname(os.path.abspath(__file__))))

import memory_hacks as mh  # noqa: E402

IS_WINDOWS = sys.platform.startswith("win")
IS_POSIX = os.name == "posix"
MIB = 1024 * 1024


def importorskip(name):
    try:
        __import__(name)
    except ImportError:
        raise unittest.SkipTest(f"{name} not installed")
    return sys.modules[name]


def assert_status_shape(status):
    assert set(status.keys()) == set(mh.STATUS_KEYS)
    for entry in status.values():
        assert set(entry.keys()) == {"requested", "effective", "detail"}
        assert isinstance(entry["requested"], bool)
        assert isinstance(entry["effective"], bool)
        assert isinstance(entry["detail"], str) and entry["detail"]


class MemoryHacksTests(unittest.TestCase):
    def setUp(self):
        self._tmp = tempfile.TemporaryDirectory()
        self.addCleanup(self._tmp.cleanup)
        self.tmp_path = Path(self._tmp.name)
        self.hacks = mh.MemoryHacks(cache_dir=self.tmp_path / "cache")
        # Cleanups run LIFO: hacks shutdown (closes mmaps/segments)
        # before the temp directory is deleted — required on Windows,
        # where open handles block deletion (WinError 32).
        self.addCleanup(self.hacks.shutdown)

    def test_config_defaults(self):
        instance = mh.MemoryHacks()
        assert instance.config == mh.DEFAULT_MEMORY_CONFIG
        assert instance.config["admin_opt_in"] is False
        assert instance.config["timer_resolution_ms"] == 1
        assert instance.config["max_locked_mb"] == 0
        assert_status_shape(instance.status)
        for entry in instance.status.values():
            assert entry["requested"] is True
            assert entry["effective"] is False
        instance.shutdown()

    def test_config_merge_partial_and_unknown_keys(self):
        instance = mh.MemoryHacks({"lock_weights": False, "max_locked_mb": 128,
                                   "not_a_real_key": True})
        assert instance.config["lock_weights"] is False
        assert instance.config["max_locked_mb"] == 128
        assert instance.config["large_pages"] is True  # default kept
        assert "not_a_real_key" not in instance.config
        assert instance.status["lock_weights"]["requested"] is False
        assert instance.status["lock_weights"]["detail"] == "disabled in config"
        instance.shutdown()

    def test_config_nested_under_memory_key(self):
        instance = mh.MemoryHacks({"memory": {"prefetch": False,
                                              "timer_resolution_ms": 0}})
        assert instance.config["prefetch"] is False
        assert instance.status["timer_resolution"]["requested"] is False
        instance.shutdown()

    def test_status_dict_is_json_serializable(self):
        hacks = self.hacks
        hacks.apply_process_hacks()
        snapshot = hacks.status_dict()
        encoded = json.dumps(snapshot)  # must not raise
        decoded = json.loads(encoded)
        assert decoded["admin_opt_in"] is False
        assert decoded["platform"] == sys.platform
        assert decoded["locked_bytes"] == 0
        assert decoded["max_locked_bytes"] > 0
        assert_status_shape(decoded["hacks"])
        for key in mh.STATUS_KEYS:
            assert decoded[key] == decoded["hacks"][key]

    def test_admin_off_large_pages_skipped_and_arena_not_large(self):
        hacks = self.hacks
        assert "skipped: admin opt-in off" in hacks.status["large_pages"]["detail"]
        assert hacks.status["large_pages"]["effective"] is False
        arena = hacks.arena_alloc(MIB, "weights")
        assert arena is not None
        assert arena.large_pages is False
        assert "skipped: admin opt-in off" in hacks.status["large_pages"]["detail"]
        assert hacks.status["large_pages"]["effective"] is False
        arena.close()

    @unittest.skipIf(IS_WINDOWS, reason="POSIX nice gate; Windows uses priority class")
    def test_admin_off_priority_nice_skipped(self):
        hacks = self.hacks
        nice_before = os.nice(0)
        status = hacks.apply_process_hacks()
        assert status["priority_boost"]["requested"] is True
        assert status["priority_boost"]["effective"] is False
        assert "skipped: admin opt-in off" in status["priority_boost"]["detail"]
        assert os.nice(0) == nice_before  # nice was not attempted

    def test_admin_off_lock_over_safe_threshold_skipped(self):
        instance = mh.MemoryHacks({"max_locked_mb": 512})  # cap is not the blocker
        # 65 MiB > 64 MiB safe threshold; refused before any OS call, so a
        # bogus address is fine and the refusal is deterministic.
        assert instance.lock_region(0x100000, 65 * MIB, "big") is False
        assert instance.locked_bytes == 0
        assert "skipped: admin opt-in off" in instance.status["lock_weights"]["detail"]
        assert instance.status["lock_weights"]["effective"] is False
        instance.shutdown()

    def test_protect_buffers_admin_gate_and_disabled(self):
        instance = mh.MemoryHacks({"max_locked_mb": 512})
        big = bytearray(65 * MIB)
        assert instance.protect_buffers([big], "index") is False
        assert "skipped: admin opt-in off" in \
            instance.status["protect_index_and_cache"]["detail"]
        assert instance.locked_bytes == 0
        instance.shutdown()

        disabled = mh.MemoryHacks({"protect_index_and_cache": False})
        assert disabled.protect_buffers([bytearray(4096)], "index") is False
        assert disabled.status["protect_index_and_cache"]["requested"] is False
        disabled.shutdown()

    def test_arena_alloc_write_numpy_view_close(self):
        hacks = self.hacks
        arena = hacks.arena_alloc(100_000, "scratch")
        assert arena is not None
        assert arena.address > 0
        assert arena.size >= 100_000
        view = arena.numpy_view()
        assert view.dtype.name == "uint8"
        assert view.size == arena.size
        view[:4] = [10, 20, 30, 40]
        # The numpy view really shares the arena memory.
        raw = (ctypes.c_uint8 * 4).from_address(arena.address)
        assert list(raw) == [10, 20, 30, 40]
        floats = arena.numpy_view("float32")
        floats[0] = 1.5
        self.assertAlmostEqual(float(floats[0]), 1.5)
        arena.close()
        arena.close()  # idempotent
        with self.assertRaises(ValueError):
            arena.numpy_view()

    def test_arena_alloc_invalid_size_returns_none(self):
        hacks = self.hacks
        assert hacks.arena_alloc(0) is None
        assert hacks.arena_alloc(-5) is None

    def test_auto_lock_cap_bytes(self):
        gib = 1024 * MIB
        # Auto: min(50% RAM, 4 GiB).
        assert mh.auto_lock_cap_bytes(16 * gib, 0) == 4 * gib
        assert mh.auto_lock_cap_bytes(2 * gib, 0) == 1 * gib
        # Unknown RAM fallback.
        assert mh.auto_lock_cap_bytes(0, 0) == 256 * MIB
        # Explicit cap honored...
        assert mh.auto_lock_cap_bytes(16 * gib, 128) == 128 * MIB
        assert mh.auto_lock_cap_bytes(0, 128) == 128 * MIB
        # ...but never above 75% of known RAM.
        assert mh.auto_lock_cap_bytes(4 * gib, 1024 * 1024) == 3 * gib

    def test_lock_cap_refusal_is_deterministic(self):
        instance = mh.MemoryHacks({"max_locked_mb": 1})
        assert instance.max_locked_bytes == MIB
        # Over-cap requests are refused before any OS call.
        assert instance.lock_region(0x100000, 2 * MIB, "over-cap") is False
        assert instance.lock_buffer(bytearray(2 * MIB), "over-cap") is False
        assert instance.locked_bytes == 0
        assert "cap" in instance.status["lock_weights"]["detail"]
        instance.shutdown()

    def test_lock_small_buffer_status_shape(self):
        hacks = self.hacks
        buf = bytearray(8192)
        result = hacks.lock_buffer(buf, "small")
        assert isinstance(result, bool)
        assert_status_shape(hacks.status)
        if result:
            assert hacks.locked_bytes >= 8192
            assert hacks.status["lock_weights"]["effective"] is True
        else:
            # Sandbox may deny mlock; the detail must say why, honestly.
            assert hacks.locked_bytes == 0
            assert hacks.status["lock_weights"]["effective"] is False
            assert "failed" in hacks.status["lock_weights"]["detail"]
        hacks.shutdown()
        assert hacks.locked_bytes == 0

    def test_lock_buffer_numpy_and_bytes(self):
        hacks = self.hacks
        np = importorskip("numpy")
        array = np.zeros(4096, dtype=np.uint8)
        result = hacks.lock_buffer(array, "numpy")
        assert isinstance(result, bool)
        result = hacks.lock_buffer(b"x" * 4096, "bytes")
        assert isinstance(result, bool)
        assert hacks.lock_buffer(object(), "junk") is False
        hacks.shutdown()
        assert hacks.locked_bytes == 0

    def test_protect_buffers_small_shape(self):
        hacks = self.hacks
        buffers = [bytearray(4096), bytearray(4096)]
        result = hacks.protect_buffers(buffers, "kv-cache")
        assert isinstance(result, bool)
        if result:
            assert hacks.status["protect_index_and_cache"]["effective"] is True
            assert hacks.locked_bytes >= 8192
        assert hacks.protect_buffers([], "empty") is False
        hacks.shutdown()
        assert hacks.locked_bytes == 0

    def test_mmap_file_and_prefetch(self):
        hacks = self.hacks
        tmp_path = self.tmp_path
        weights = tmp_path / "weights.bin"
        weights.write_bytes(b"w" * 100_000)
        mm = hacks.mmap_file(weights)
        assert mm is not None
        assert bytes(mm[:8]) == b"w" * 8
        assert hacks.status["mmap_weights"]["effective"] is True
        assert hacks.prefetch_path(weights) is True
        assert hacks.status["prefetch"]["effective"] is True
        # Prefetch the mapping itself by address.
        np = importorskip("numpy")
        address = np.frombuffer(mm, dtype=np.uint8).ctypes.data
        result = hacks.prefetch_region(address, len(mm))
        assert isinstance(result, bool)
        if IS_POSIX:
            assert result is True
        hacks.shutdown()
        with self.assertRaises(ValueError):
            mm[0]  # mapping closed by shutdown

    def test_mmap_file_missing_and_disabled(self):
        tmp_path = self.tmp_path
        instance = mh.MemoryHacks()
        assert instance.mmap_file(tmp_path / "nope.bin") is None
        assert instance.status["mmap_weights"]["effective"] is False
        instance.shutdown()

        disabled = mh.MemoryHacks({"mmap_weights": False, "prefetch": False})
        weights = tmp_path / "w.bin"
        weights.write_bytes(b"data")
        assert disabled.mmap_file(weights) is None
        assert disabled.prefetch_path(weights) is False
        assert disabled.prefetch_region(0x1000, 4096) is False
        disabled.shutdown()

    def test_apply_process_hacks_idempotent_and_status(self):
        hacks = self.hacks
        first = hacks.apply_process_hacks()
        assert_status_shape(first)
        second = hacks.apply_process_hacks()
        assert first == second  # idempotent, timer not begun twice
        if IS_POSIX:
            # Timer resolution is a Windows concept; honest not-applicable.
            assert first["timer_resolution"]["effective"] is False
            assert "not applicable" in first["timer_resolution"]["detail"]
        # NUMA: either multi-node effective, or single-node not applicable.
        numa = first["numa_aware"]
        if not numa["effective"]:
            assert "single NUMA node" in numa["detail"]
        hacks.shutdown()
        hacks.shutdown()  # idempotent
        # Reusable after shutdown.
        again = hacks.apply_process_hacks()
        assert_status_shape(again)
        hacks.shutdown()

    def test_gpu_pinned_alloc_honest_status(self):
        hacks = self.hacks
        pinned = hacks.gpu_pinned_alloc(4096)
        if pinned is None:
            # No CUDA here: status must say so, never claim pinned.
            assert hacks.status["gpu_pinned_memory"]["effective"] is False
            assert "CUDA" in hacks.status["gpu_pinned_memory"]["detail"]
        else:
            assert pinned.size == 4096
            assert pinned.address > 0
            view = pinned.numpy_view()
            view[0] = 7
            assert view[0] == 7
            pinned.close()
        disabled = mh.MemoryHacks({"gpu_pinned_memory": False})
        assert disabled.gpu_pinned_alloc(4096) is None
        disabled.shutdown()

    def test_get_write_watch_posix_returns_none(self):
        if IS_WINDOWS:
            raise unittest.SkipTest("write watch is a Windows API")
        assert mh.get_write_watch(0x10000, 4096) is None
        assert mh.MemoryHacks.get_write_watch(0x10000, 4096) is None

    def test_select_p_core_mask_hybrid_with_smt(self):
        topology = []
        # 4 P-cores (efficiency 2), each with an SMT sibling thread.
        for core in range(4):
            topology.append({"cpu": core, "efficiency_class": 2,
                             "physical_id": 0, "core_id": core,
                             "smt_sibling": False})
            topology.append({"cpu": 8 + core, "efficiency_class": 2,
                             "physical_id": 0, "core_id": core,
                             "smt_sibling": True})
        # 4 E-cores (efficiency 1), no SMT.
        for core in range(4, 8):
            topology.append({"cpu": core, "efficiency_class": 1,
                             "physical_id": 0, "core_id": core,
                             "smt_sibling": False})
        assert mh.select_p_core_mask(topology) == [0, 1, 2, 3]

    def test_select_p_core_mask_uniform_and_empty(self):
        assert mh.select_p_core_mask([]) == []
        topology = [
            {"cpu": 0, "efficiency_class": 0, "physical_id": 0, "core_id": 0},
            {"cpu": 1, "efficiency_class": 0, "physical_id": 0, "core_id": 0},
            {"cpu": 2, "efficiency_class": 0, "physical_id": 0, "core_id": 1},
            {"cpu": 3, "efficiency_class": 0, "physical_id": 0, "core_id": 1},
        ]
        # One logical CPU per physical core even without a hybrid split.
        assert mh.select_p_core_mask(topology) == [0, 2]

    def test_parse_linux_topology_cpuinfo(self):
        cpuinfo = (
            "processor\t: 0\nphysical id\t: 0\ncore id\t: 0\n\n"
            "processor\t: 1\nphysical id\t: 0\ncore id\t: 0\n\n"
            "processor\t: 2\nphysical id\t: 0\ncore id\t: 1\n\n"
            "processor\t: 3\nphysical id\t: 0\ncore id\t: 1\n"
        )
        parsed = mh.parse_linux_topology(cpuinfo)
        assert [e["cpu"] for e in parsed] == [0, 1, 2, 3]
        assert [e["smt_sibling"] for e in parsed] == [False, True, False, True]
        assert mh.select_p_core_mask(parsed) == [0, 2]

    def test_parse_linux_topology_sysfs_dict(self):
        sysfs = {
            0: {"physical_package_id": 0, "core_id": 0, "cpu_capacity": 1024},
            1: {"physical_package_id": 0, "core_id": 1, "cpu_capacity": 1024},
            2: {"physical_package_id": 0, "core_id": 2, "cpu_capacity": 512},
            3: {"physical_package_id": 0, "core_id": 3, "cpu_capacity": 512},
        }
        parsed = mh.parse_linux_topology(sysfs)
        assert [e["efficiency_class"] for e in parsed] == [1024, 1024, 512, 512]
        # Higher capacity = faster cores win.
        assert mh.select_p_core_mask(parsed) == [0, 1]
        named = {f"cpu{k}": v for k, v in sysfs.items()}
        assert mh.parse_linux_topology(named) == parsed

    def test_dirty_pages(self):
        page = 4096
        old = b"a" * page + b"b" * page + b"c" * page
        assert mh.dirty_pages(old, old) == []
        changed = b"a" * page + b"B" * page + b"c" * page
        assert mh.dirty_pages(old, changed) == [1]
        appended = old + b"d" * page
        assert mh.dirty_pages(old, appended) == [3]
        assert mh.dirty_pages(b"", b"x" * 10) == [0]
        assert mh.dirty_pages(old, b"") == []
        # Small page size, partial last page.
        assert mh.dirty_pages(b"aaaabbbb", b"aaaabbxb", page_size=4) == [1]
        with self.assertRaises(ValueError):
            mh.dirty_pages(b"a", b"b", page_size=0)

    def test_prefix_cache_roundtrip_with_bytes(self):
        tmp_path = self.tmp_path
        path = tmp_path / "prefix.cache"
        entries = [
            {"key": "hello", "kv": b"\x00\x01\x02\xff" * 100,
             "meta": {"layers": [b"aa", b"bb"], "count": 3}},
            {"key": "world", "kv": b"", "score": 0.25},
        ]
        stats = mh.save_prefix_cache(path, entries, "model-a", "hash-1", 10 * MIB)
        assert stats["written_bytes"] > 0
        assert stats["written_bytes"] == path.stat().st_size
        assert stats["total_pages"] >= 1
        assert stats["dirty_pages"] == stats["total_pages"]  # first write
        assert stats["entries_written"] == 2
        loaded = mh.load_prefix_cache(path, "model-a", "hash-1", 10 * MIB)
        assert loaded == entries
        # Identical re-save: no dirty pages.
        stats2 = mh.save_prefix_cache(path, entries, "model-a", "hash-1", 10 * MIB)
        assert stats2["dirty_pages"] == 0
        assert stats2["written_bytes"] == stats["written_bytes"]

    def test_prefix_cache_mismatch_corrupt_oversize_missing(self):
        tmp_path = self.tmp_path
        path = tmp_path / "prefix.cache"
        entries = [{"key": "k", "kv": b"v" * 5000}]
        mh.save_prefix_cache(path, entries, "model-a", "hash-1", 10 * MIB)
        # Model / config mismatch.
        assert mh.load_prefix_cache(path, "model-b", "hash-1", 10 * MIB) is None
        assert mh.load_prefix_cache(path, "model-a", "hash-2", 10 * MIB) is None
        # Oversize for the loader's budget.
        assert mh.load_prefix_cache(path, "model-a", "hash-1", 100) is None
        # Missing file.
        assert mh.load_prefix_cache(tmp_path / "nope", "model-a", "hash-1",
                                    10 * MIB) is None
        # Corruption: flip a payload byte (checksum must catch it).
        content = bytearray(path.read_bytes())
        content[-1] ^= 0xFF
        path.write_bytes(bytes(content))
        assert mh.load_prefix_cache(path, "model-a", "hash-1", 10 * MIB) is None
        # Truncation and garbage.
        path.write_bytes(content[:20])
        assert mh.load_prefix_cache(path, "model-a", "hash-1", 10 * MIB) is None
        path.write_bytes(b"not a cache at all")
        assert mh.load_prefix_cache(path, "model-a", "hash-1", 10 * MIB) is None

    def test_prefix_cache_save_drops_oldest_to_fit(self):
        tmp_path = self.tmp_path
        path = tmp_path / "prefix.cache"
        entries = [{"key": f"k{i}", "kv": b"x" * 4000} for i in range(10)]
        stats = mh.save_prefix_cache(path, entries, "m", "h", 9000)
        assert 0 < stats["written_bytes"] <= 9000
        assert stats["entries_dropped"] > 0
        loaded = mh.load_prefix_cache(path, "m", "h", 9000)
        assert loaded is not None
        assert len(loaded) == stats["entries_written"]
        # The survivors are the newest entries.
        assert loaded[-1]["key"] == "k9"

    def test_shm_segment_file_shape(self):
        tmp_path = self.tmp_path
        cache_dir = tmp_path / "shm-cache"
        segment = mh.ShmSegment.create(cache_dir)
        try:
            assert re.fullmatch(r"termed-shm-[0-9a-f]{16}\.seg",
                                os.path.basename(segment.path))
            assert os.path.getsize(segment.path) == mh.SHM_SEGMENT_BYTES
            assert segment.capacity == mh.SHM_SEGMENT_BYTES - mh.SHM_HEADER_BYTES
            with open(segment.path, "rb") as fileobj:
                header = fileobj.read(mh.SHM_HEADER_BYTES)
            magic, version, state, kind, sequence, payload_len, capacity, _ = \
                struct.unpack_from("<IIIIQIII", header, 0)
            assert magic == mh.SHM_MAGIC == 0x544D5348
            assert version == 1
            assert state == mh.SHM_STATE_IDLE
            assert capacity == segment.capacity
            if IS_POSIX:
                mode = stat.S_IMODE(os.stat(cache_dir).st_mode)
                assert mode == 0o700
        finally:
            segment.close(unlink=True)
        assert not os.path.exists(segment.path)

    def test_shm_roundtrip_embeddings_and_rerank(self):
        tmp_path = self.tmp_path
        client = mh.ShmSegment.create(tmp_path / "cache")
        server = mh.ShmSegment.open(client.path)
        seen = []

        def handler(kind, payload):
            seen.append((kind, payload))
            if kind == mh.SHM_KIND_EMBEDDINGS:
                return {"vectors": [[0.1, 0.2], [0.3, 0.4]]}
            return {"scores": [0.9, 0.1]}

        try:
            for kind, payload, expected in (
                (mh.SHM_KIND_EMBEDDINGS, {"texts": ["a", "b"]},
                 {"vectors": [[0.1, 0.2], [0.3, 0.4]]}),
                (mh.SHM_KIND_RERANK, {"query": "q", "docs": ["d1", "d2"]},
                 {"scores": [0.9, 0.1]}),
            ):
                thread = threading.Thread(
                    target=lambda: server.serve_once(handler, timeout_s=5.0))
                thread.start()
                response = client.request(kind, payload, timeout_s=5.0)
                thread.join(timeout=5.0)
                assert not thread.is_alive()
                assert response == expected
            assert seen[0] == (mh.SHM_KIND_EMBEDDINGS, {"texts": ["a", "b"]})
            assert seen[1][0] == mh.SHM_KIND_RERANK
        finally:
            server.close()
            client.close(unlink=True)

    def test_shm_handler_error_becomes_runtime_error(self):
        tmp_path = self.tmp_path
        client = mh.ShmSegment.create(tmp_path / "cache")
        server = mh.ShmSegment.open(client.path)

        def handler(kind, payload):
            raise ValueError("model not loaded")

        thread = threading.Thread(
            target=lambda: server.serve_once(handler, timeout_s=5.0))
        thread.start()
        try:
            with self.assertRaisesRegex(RuntimeError, "model not loaded"):
                client.request(mh.SHM_KIND_EMBEDDINGS, {"texts": ["a"]},
                               timeout_s=5.0)
        finally:
            thread.join(timeout=5.0)
            server.close()
            client.close(unlink=True)

    def test_shm_stale_sequence_response_is_ignored(self):
        tmp_path = self.tmp_path
        """A response carrying the wrong sequence must not satisfy the
        client; only the later, correctly-sequenced response counts."""
        client = mh.ShmSegment.create(tmp_path / "cache")
        rogue = mh.ShmSegment.open(client.path)
        header = struct.Struct("<IIIIQIII")

        def rogue_server():
            # Wait for the request to land, then answer with a bogus
            # sequence first (a stale reply), and the real one after.
            deadline = time.monotonic() + 5.0
            sequence = None
            while time.monotonic() < deadline:
                fields = header.unpack_from(rogue._mm, 0)
                if fields[2] == mh.SHM_STATE_REQUEST:
                    sequence = fields[4]
                    break
                time.sleep(0.001)
            assert sequence is not None
            bogus = json.dumps({"vectors": [["stale"]]}).encode("utf-8")
            rogue._write_message(mh.SHM_STATE_RESPONSE,
                                 mh.SHM_KIND_EMBEDDINGS,
                                 sequence + 999, bogus)
            time.sleep(0.15)  # client polls and must ignore the stale reply
            real = json.dumps({"vectors": [["fresh"]]}).encode("utf-8")
            rogue._write_message(mh.SHM_STATE_RESPONSE,
                                 mh.SHM_KIND_EMBEDDINGS, sequence, real)

        thread = threading.Thread(target=rogue_server)
        thread.start()
        try:
            started = time.monotonic()
            response = client.request(mh.SHM_KIND_EMBEDDINGS, {"texts": ["a"]},
                                      timeout_s=5.0)
            elapsed = time.monotonic() - started
            assert response == {"vectors": [["fresh"]]}
            # It waited past the stale reply instead of accepting it.
            assert elapsed >= 0.1
        finally:
            thread.join(timeout=5.0)
            rogue.close()
            client.close(unlink=True)

    def test_shm_oversize_payload_raises_value_error(self):
        tmp_path = self.tmp_path
        client = mh.ShmSegment.create(tmp_path / "cache")
        try:
            with self.assertRaises(ValueError):
                client.request(mh.SHM_KIND_EMBEDDINGS,
                               {"texts": ["x" * (client.capacity + 1)]},
                               timeout_s=1.0)
            with self.assertRaises(ValueError):
                client.request(99, {}, timeout_s=1.0)  # unknown kind
        finally:
            client.close(unlink=True)

    def test_shm_request_timeout(self):
        tmp_path = self.tmp_path
        client = mh.ShmSegment.create(tmp_path / "cache")
        try:
            started = time.monotonic()
            with self.assertRaises(TimeoutError):
                client.request(mh.SHM_KIND_RERANK, {"query": "q"},
                               timeout_s=0.3)
            assert time.monotonic() - started >= 0.3
        finally:
            client.close(unlink=True)
        # serve_once with nobody asking times out as False, not a raise.
        idle = mh.ShmSegment.create(tmp_path / "cache2")
        try:
            assert idle.serve_once(lambda k, p: {}, timeout_s=0.1) is False
        finally:
            idle.close(unlink=True)

    def test_shm_open_rejects_garbage(self):
        tmp_path = self.tmp_path
        bogus = tmp_path / "bogus.seg"
        bogus.write_bytes(b"\x00" * mh.SHM_SEGMENT_BYTES)
        with self.assertRaises(ValueError):
            mh.ShmSegment.open(bogus)

    def test_memory_hacks_creates_and_cleans_shm(self):
        hacks = self.hacks
        tmp_path = self.tmp_path
        segment = hacks.create_shm_segment()
        assert segment is not None
        assert os.path.exists(segment.path)
        assert hacks.status["shared_memory_ipc"]["effective"] is True
        path = segment.path
        hacks.shutdown()
        assert not os.path.exists(path)  # unlinked at shutdown

        disabled = mh.MemoryHacks({"shared_memory_ipc": False},
                                  cache_dir=tmp_path / "cache2")
        assert disabled.create_shm_segment() is None
        disabled.shutdown()


if __name__ == "__main__":
    unittest.main()
