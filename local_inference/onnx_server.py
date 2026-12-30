#!/usr/bin/env python3
"""termed local ONNX inference server.

Serves an OpenAI-compatible ``/v1`` API from local ONNX models using ONNX
Runtime, so termed's built-in agent runs inference on this machine with no
network and no API key. This is termed's default provider, and the failover
target when a custom provider fails.

Usage:
    python3 onnx_server.py --model onnx-community/Qwen2.5-Coder-0.5B-Instruct
    python3 onnx_server.py --model /path/to/model-dir   # local dir with model.onnx + tokenizer.json

Endpoints:
    GET  /healthz                  {"status": "ok"|"loading"|"failed", ...runtime}
    GET  /v1/models                OpenAI model list
    POST /v1/chat/completions      OpenAI chat completions (streaming SSE supported)
    POST /v1/embeddings            OpenAI embeddings (local encoder model)
    POST /v1/rerank                cross-encoder reranking (when configured)
    POST /admin/shutdown           stop the server (loopback convenience for termed)

Runtime operation is configured with ``--config-json`` (termed passes its
``agent.onnx`` settings verbatim): execution-provider chain with fallback,
threading/spinning/affinity, graph optimization + optimized-graph cache,
EP context cache, weight-variant (precision) policy, chunked prefill,
prefix KV-cache reuse across turns, speculative decoding with an optional
draft model, modern sampling (top-k/min-p/penalties/seed), and embedding
pooling/prefix/Matryoshka options. The nested ``memory`` config drives the
opt-in memory hacks in memory_hacks.py (locked/mmap/large-page weights,
prefetch, priority/affinity/timer, GPU pinned staging, protected prefix
cache persisted across restarts, and a shared-memory segment serving
embeddings/rerank beside HTTP; chat streaming stays HTTP). Admin-only
hacks need ``memory.admin_opt_in``. See docs/local-inference.md.

The model is loaded in a background thread: /healthz reports "loading"
until the model is ready, then "ok" (or "failed" with the error). Chat
requests before the model is ready get HTTP 503.

Tool calling: small on-device models emit ``<tool_call>`` text, which the
client parses; a ``tools`` field in the request is accepted and ignored.

Requires: onnxruntime, tokenizers, numpy (see requirements.txt). For
DirectML on Windows install onnxruntime-directml instead; for CUDA use
onnxruntime-gpu.
"""

from __future__ import annotations

import argparse
import atexit
import base64
import gc
import hashlib
import json
import math
import os
import sys
import threading
import time
import urllib.error
import urllib.request
from collections import OrderedDict
from dataclasses import dataclass, field
from http.server import BaseHTTPRequestHandler, ThreadingHTTPServer

try:
    from memory_hacks import (
        MemoryHacks,
        ShmSegment,
        load_prefix_cache,
        save_prefix_cache,
    )
except ImportError:  # imported from outside local_inference/: sibling module
    sys.path.insert(0, os.path.dirname(os.path.abspath(__file__)))
    from memory_hacks import (  # noqa: E402
        MemoryHacks,
        ShmSegment,
        load_prefix_cache,
        save_prefix_cache,
    )

__version__ = "2.1.3"
DEFAULT_MODEL = "onnx-community/Qwen2.5-Coder-0.5B-Instruct"
# Small retrieval-grade encoder for /v1/embeddings. ~34 MB quantised, CLS
# pooling with a query instruction (see EMBEDDING_PRESETS).
DEFAULT_EMBEDDING_MODEL = "Xenova/bge-small-en-v1.5"
MAX_BODY_BYTES = 8 * 1024 * 1024
MAX_OUTPUT_TOKENS = 8192
USER_AGENT = f"termed-onnx-server/{__version__}"
# Hub base URL. Override with HF_ENDPOINT (e.g. https://hf-mirror.com) when
# huggingface.co is blocked or resets connections on a corporate network.
HUB = os.environ.get("HF_ENDPOINT", "https://huggingface.co").rstrip("/")
# (connect+read) timeouts per attempt; network resets are common enough that a
# single attempt is not good enough to decide a model cannot be fetched.
LIST_TIMEOUT = 30
DOWNLOAD_TIMEOUT = 120


class ClientGone(Exception):
    """The client closed the connection mid-stream (for example a cancelled turn)."""


#: Seconds of upstream silence after which a streaming chat response
#: sends an SSE comment keepalive, so the client's per-read stall
#: timeout (minimum 15s) never aborts a live generation.
SSE_KEEPALIVE_SECONDS = 5.0


class HubError(RuntimeError):
    """The model could not be fetched from the Hub after several attempts."""


def load_tokenizer(path: str):
    """Load tokenizer.json across tokenizers versions: 1.x splits loading
    (Tokenizer) from use (CompiledTokenizer via .compile())."""
    from tokenizers import Tokenizer

    tokenizer = Tokenizer.from_file(path)
    if not hasattr(tokenizer, "encode") and hasattr(tokenizer, "compile"):
        tokenizer = tokenizer.compile()
    return tokenizer


def log(msg: str) -> None:
    print(f"[onnx-server] {msg}", file=sys.stderr, flush=True)


def default_cache_dir() -> str:
    xdg = os.environ.get("XDG_CONFIG_HOME", "")
    base = xdg if os.path.isabs(xdg) else os.path.expanduser("~/.config")
    return os.path.join(base, "termed", "onnx-models")


def config_hash(config_json: str) -> str:
    """FNV-1a 64-bit over the exact config string; termed computes the same
    hash and restarts the server when settings change."""
    h = 0xCBF29CE484222325
    for byte in config_json.encode("utf-8"):
        h ^= byte
        h = (h * 0x100000001B3) & 0xFFFFFFFFFFFFFFFF
    return f"{h:016x}"


# --------------------------------------------------------------------------
# Runtime configuration
# --------------------------------------------------------------------------

@dataclass
class RuntimeConfig:
    """Mirror of termed's `agent.onnx` settings (see src/config.rs)."""

    execution_providers: list = field(default_factory=list)
    device_id: int | None = None
    intra_threads: int = 0
    inter_threads: int = 0
    graph_optimization: str = "all"
    precision: str = "auto"
    optimized_cache: bool = True
    ep_context_cache: bool = True
    allow_spinning: bool = True
    spin_duration_us: int = 0
    thread_affinity: str = ""
    memory_pattern: bool = True
    cpu_arena: bool = True
    denormal_as_zero: bool = True
    prepacking: bool = True
    deterministic: bool = False
    profiling: str = ""
    warmup: bool = True
    context_length: int = 8192
    chunked_prefill_tokens: int = 512
    prefix_cache: bool = True
    prefix_cache_entries: int = 8
    prefix_cache_mb: int = 256
    temperature: float = 0.2
    top_p: float = 0.9
    top_k: int = 40
    min_p: float = 0.05
    repetition_penalty: float = 1.1
    frequency_penalty: float = 0.0
    presence_penalty: float = 0.0
    seed: int | None = None
    draft_model: str = ""
    speculative_tokens: int = 4
    embedding_pooling: str = "auto"
    embedding_query_prefix: str | None = None
    embedding_passage_prefix: str | None = None
    embedding_dimensions: int = 0
    embedding_batch_tokens: int = 8192
    embedding_max_length: int = 512
    rerank_model: str = ""
    # Nested memory-hack settings (see memory_hacks.py); defaults are
    # merged inside MemoryHacks, so {} means "canonical defaults".
    memory: dict = field(default_factory=dict)

    @classmethod
    def from_json(cls, text: str) -> "RuntimeConfig":
        cfg = cls()
        if not text:
            return cfg
        try:
            data = json.loads(text)
        except ValueError as exc:
            raise RuntimeError(f"invalid --config-json: {exc}") from exc
        if not isinstance(data, dict):
            raise RuntimeError("--config-json must be a JSON object")
        for key, value in data.items():
            if hasattr(cfg, key):
                setattr(cfg, key, value)
        return cfg


# Execution-provider name aliases -> ONNX Runtime provider names.
EP_ALIASES = {
    "cuda": "CUDAExecutionProvider",
    "directml": "DmlExecutionProvider",
    "dml": "DmlExecutionProvider",
    "coreml": "CoreMLExecutionProvider",
    "rocm": "ROCMExecutionProvider",
    "migraphx": "MIGraphXExecutionProvider",
    "openvino": "OpenVINOExecutionProvider",
    "qnn": "QNNExecutionProvider",
    "xnnpack": "XnnpackExecutionProvider",
    "webgpu": "WebGpuExecutionProvider",
    "azure": "AzureExecutionProvider",
    "cpu": "CPUExecutionProvider",
}
# Auto chain: best accelerator first, CPU always last as the safety net.
EP_AUTO_CHAIN = [
    "CUDAExecutionProvider",
    "DmlExecutionProvider",
    "CoreMLExecutionProvider",
    "MIGraphXExecutionProvider",
    "ROCMExecutionProvider",
    "OpenVINOExecutionProvider",
    "QNNExecutionProvider",
    "XnnpackExecutionProvider",
    "CPUExecutionProvider",
]
GPU_EPS = {
    "CUDAExecutionProvider",
    "DmlExecutionProvider",
    "CoreMLExecutionProvider",
    "MIGraphXExecutionProvider",
    "ROCMExecutionProvider",
    "WebGpuExecutionProvider",
}


def ep_chain(config: RuntimeConfig, available: list[str]) -> list[str]:
    """Ordered provider list to attempt: the configured preference order
    (filtered to what this ONNX Runtime build actually has), or the auto
    chain. CPU is always appended so a session can always be created."""
    avail = set(available)
    if config.execution_providers:
        wanted = []
        for name in config.execution_providers:
            ep = EP_ALIASES.get(str(name).strip().lower(), str(name).strip())
            if ep in avail and ep not in wanted:
                wanted.append(ep)
    else:
        wanted = [ep for ep in EP_AUTO_CHAIN if ep in avail]
    if "CPUExecutionProvider" in avail and "CPUExecutionProvider" not in wanted:
        wanted.append("CPUExecutionProvider")
    return wanted or ["CPUExecutionProvider"]


def ep_options(ep: str, config: RuntimeConfig) -> dict:
    """Provider options that matter for transformer inference per EP."""
    device = config.device_id
    if ep == "CUDAExecutionProvider":
        opts = {
            "arena_extend_strategy": "kNextPowerOfTwo",
            "cudnn_conv_algo_search": "HEURISTIC",
            "do_copy_in_default_stream": "1",
        }
        if device is not None:
            opts["device_id"] = str(device)
        return opts
    if ep == "DmlExecutionProvider":
        return {"device_id": str(device)} if device is not None else {}
    if ep == "CoreMLExecutionProvider":
        return {
            "MLComputeUnits": "ALL",
            "ModelFormat": "MLProgram",
            "RequireStaticInputShapes": "0",
            "EnableOnSubgraphs": "1",
        }
    if ep in ("ROCMExecutionProvider", "MIGraphXExecutionProvider"):
        opts = {}
        if device is not None:
            opts["device_id"] = str(device)
        if ep == "MIGraphXExecutionProvider":
            opts["migraphx_fp16_enable"] = "1"
        return opts
    if ep == "OpenVINOExecutionProvider":
        return {"device_type": "AUTO", "precision": "FP16"}
    if ep == "XnnpackExecutionProvider":
        threads = config.intra_threads or physical_cores()
        return {"intra_op_num_threads": str(threads)}
    return {}


def physical_cores() -> int:
    """Physical core count where detectable; SMT siblings mostly burn power
    in single-token decode. Falls back to logical count."""
    try:
        affinity = len(os.sched_getaffinity(0))  # type: ignore[attr-defined]
    except (AttributeError, OSError):
        affinity = 0
    logical = os.cpu_count() or 1
    if sys.platform.startswith("linux"):
        try:
            cores = set()
            physical = core = None
            with open("/proc/cpuinfo", encoding="utf-8", errors="ignore") as fh:
                for line in fh:
                    if line.startswith("physical id"):
                        physical = line.split(":", 1)[1].strip()
                    elif line.startswith("core id"):
                        core = line.split(":", 1)[1].strip()
                    elif not line.strip() and physical is not None and core is not None:
                        cores.add((physical, core))
                        physical = core = None
            if cores:
                return max(1, min(len(cores), affinity or logical))
        except OSError:
            pass
    if affinity:
        return affinity
    # Unknown topology (Windows/macOS): half the logical count is the usual
    # physical count under SMT; a wrong guess here only costs a little speed.
    return max(1, logical // 2) if logical > 4 else logical


def _optimized_cache_path(cache_dir: str, model_path: str, chain: list[str],
                          config: RuntimeConfig) -> str:
    try:
        stamp = int(os.path.getmtime(model_path))
        size = os.path.getsize(model_path)
    except OSError:
        stamp = size = 0
    key = hashlib.sha256(
        f"{model_path}|{stamp}|{size}|{','.join(chain)}|{config.precision}|"
        f"{config.graph_optimization}".encode()
    ).hexdigest()[:24]
    return os.path.join(cache_dir, "optimized", f"{key}.onnx")


def session_options(ort, config: RuntimeConfig, model_path: str,
                    chain: list[str], cache_dir: str):
    """Build SessionOptions with every runtime knob the config exposes."""
    opts = ort.SessionOptions()
    levels = {
        "disabled": ort.GraphOptimizationLevel.ORT_DISABLE_ALL,
        "basic": ort.GraphOptimizationLevel.ORT_ENABLE_BASIC,
        "extended": ort.GraphOptimizationLevel.ORT_ENABLE_EXTENDED,
        "all": ort.GraphOptimizationLevel.ORT_ENABLE_ALL,
    }
    opts.graph_optimization_level = levels.get(
        str(config.graph_optimization).lower(),
        ort.GraphOptimizationLevel.ORT_ENABLE_ALL,
    )
    intra = config.intra_threads or physical_cores()
    opts.intra_op_num_threads = max(1, intra)
    if config.inter_threads:
        opts.inter_op_num_threads = config.inter_threads
        opts.execution_mode = ort.ExecutionMode.ORT_PARALLEL
    else:
        opts.execution_mode = ort.ExecutionMode.ORT_SEQUENTIAL
    opts.enable_mem_pattern = bool(config.memory_pattern)
    opts.enable_cpu_mem_arena = bool(config.cpu_arena)
    if config.profiling:
        opts.enable_profiling = True
        opts.profile_file_prefix = config.profiling
    if config.optimized_cache and config.graph_optimization != "disabled":
        path = _optimized_cache_path(cache_dir, model_path, chain, config)
        try:
            os.makedirs(os.path.dirname(path), exist_ok=True)
            opts.optimized_model_filepath = path
        except OSError:
            pass
    entries = {
        "session.intra_op.allow_spinning": "1" if config.allow_spinning else "0",
        "session.inter_op.allow_spinning": "1" if config.allow_spinning else "0",
        "session.set_denormal_as_zero": "1" if config.denormal_as_zero else "0",
    }
    if config.spin_duration_us:
        entries["session.intra_op.spin_duration_us"] = str(config.spin_duration_us)
        entries["session.inter_op.spin_duration_us"] = str(config.spin_duration_us)
    if config.thread_affinity:
        entries["session.intra_op_thread_affinity"] = config.thread_affinity
    if not config.prepacking:
        entries["session.disable_prepacking"] = "1"
    if config.deterministic:
        entries["session.use_deterministic_compute"] = "1"
    if any(ep in GPU_EPS for ep in chain):
        entries["session.use_device_allocator_for_initializers"] = "1"
    if config.ep_context_cache and any(
        ep != "CPUExecutionProvider" for ep in chain
    ):
        # Compiled-EP context (DirectML/OpenVINO/QNN/CoreML) cached next to
        # the optimized graph so later loads skip kernel compilation.
        ctx = _optimized_cache_path(cache_dir, model_path, chain, config) + ".ctx"
        try:
            os.makedirs(os.path.dirname(ctx), exist_ok=True)
            entries["ep.context_enable"] = "1"
            entries["ep.context_file_path"] = ctx
            entries["ep.context_embed_mode"] = "0"
        except OSError:
            pass
    for key, value in entries.items():
        try:
            opts.add_session_config_entry(key, value)
        except Exception:  # noqa: BLE001 - older runtimes reject new keys
            pass
    return opts


def _external_data_sidecars(model_path: str) -> list[str]:
    """External-data files belonging to `model_path` (model.onnx.data,
    model.onnx_data, model.data, ...). Their presence means the graph
    references weights by relative path, so the session must load by path;
    loading from bytes would break those references."""
    directory = os.path.dirname(os.path.abspath(model_path))
    base = os.path.basename(model_path)
    stem = base[:-5] if base.endswith(".onnx") else base
    wanted = {base + ".data", base + "_data", stem + ".data", stem + "_data"}
    sidecars = []
    try:
        names = os.listdir(directory)
    except OSError:
        return sidecars
    for name in sorted(names):
        if name == base:
            continue
        if name in wanted or name.startswith(base + "."):
            path = os.path.join(directory, name)
            if os.path.isfile(path):
                sidecars.append(path)
    return sidecars


def _explicitly_off(memory, key: str) -> bool:
    """True only when the config dict explicitly disables a hack;
    absent keys mean canonical defaults (merged in MemoryHacks)."""
    return isinstance(memory, dict) and memory.get(key) is False


def _prepare_weight_source(model_path: str, hacks, label: str,
                           memory=None):
    """Pick how ORT receives the weights, applying the memory hacks.

    Precedence (one path only, so weights are never held twice by us):
    large-page arena when large pages are actually effective, else mmap,
    else plain path. External-data models always load by path (relative
    weight references), with mmap/prefetch/lock applied to the files.
    ORT accepts only a path or bytes, so arena/mmap buffers are copied by
    ORT at load; the arena/mmap copy stays resident (locked/protected per
    config) for the session's lifetime via the returned keepalive list.
    Returns (source, keepalive, detail)."""
    if hacks is None:
        return model_path, [], "path load (memory hacks not configured)"

    def call(fn, *args):
        try:
            return fn(*args)
        except Exception as exc:  # noqa: BLE001 - hacks never block loading
            log(f"memory hack failed for {label} ({exc}); continuing")
            return None

    sidecars = _external_data_sidecars(model_path)
    if not _explicitly_off(memory, "prefetch"):
        for path in [model_path, *sidecars]:
            call(hacks.prefetch_path, path)
    try:
        size = os.path.getsize(model_path)
    except OSError:
        size = 0
    protect = label == "embedding" and not _explicitly_off(
        memory, "protect_index_and_cache"
    )  # server-side index protection (hack 10)
    lock = not _explicitly_off(memory, "lock_weights")

    if sidecars:
        keepalive = []
        for path in [model_path, *sidecars]:
            mapped = call(hacks.mmap_file, path)
            if mapped is not None:
                keepalive.append(mapped)
                if lock:
                    call(hacks.lock_buffer, mapped, label)
                if protect:
                    call(hacks.protect_buffers, [mapped], label)
        return model_path, keepalive, (
            "external-data model: path load; mmap+prefetch+lock on model "
            "and sidecars, ORT reads the weights itself"
        )

    mapped = (
        call(hacks.mmap_file, model_path)
        if size and not _explicitly_off(memory, "mmap_weights") else None
    )
    # Large pages are admin-gated; without opt-in an arena would be a
    # normal-page duplicate of the mmap, so don't allocate one at all.
    admin = isinstance(memory, dict) and memory.get("admin_opt_in") is True
    arena = (
        call(hacks.arena_alloc, size, label)
        if size and admin and not _explicitly_off(memory, "large_pages")
        else None
    )
    if arena is not None and getattr(arena, "large_pages", False):
        try:
            import numpy as np

            view = arena.numpy_view("uint8")
            if mapped is not None:
                view[:size] = np.frombuffer(mapped, dtype=np.uint8)[:size]
            else:
                with open(model_path, "rb") as fh:
                    view[:size] = np.frombuffer(fh.read(), dtype=np.uint8)[:size]
            source = bytes(view[:size])
            if lock:
                call(hacks.lock_buffer, view[:size], label)
            if protect:
                call(hacks.protect_buffers, [view[:size]], label)
            keepalive = [arena] + ([mapped] if mapped is not None else [])
            return source, keepalive, (
                "large-page arena holds the weight bytes (prefetched via "
                "mmap, locked per config); ORT copies from bytes, its "
                "internal allocations are not in the arena"
            )
        except Exception as exc:  # noqa: BLE001 - fall through to mmap
            log(f"arena weight load failed for {label} ({exc}); using mmap")
            call(arena.close)
            arena = None
    elif arena is not None:
        # Large pages not effective (no admin opt-in / unsupported): an
        # ordinary arena copy would just duplicate the mmap, so drop it.
        call(arena.close)

    if mapped is not None:
        if lock:
            call(hacks.lock_buffer, mapped, label)
        if protect:
            call(hacks.protect_buffers, [mapped], label)
        return bytes(mapped), [mapped], (
            "mmap+prefetch+lock; ORT copies from bytes(mmap), the mapping "
            "stays resident for the session lifetime"
        )
    return model_path, [], "path load (mmap unavailable or disabled); prefetch attempted"


def _try_create_session(ort, source, model_path: str,
                        config: RuntimeConfig, cache_dir: str):
    """Create a session from `source` (path or bytes) on the best available
    EP chain, dropping providers that fail until one works."""
    available = list(ort.get_available_providers())
    chain = ep_chain(config, available)
    last_error: Exception | None = None
    while chain:
        providers = [
            (ep, ep_options(ep, config)) if ep_options(ep, config) else ep
            for ep in chain
        ]
        try:
            opts = session_options(ort, config, model_path, chain, cache_dir)
            session = ort.InferenceSession(
                source, sess_options=opts, providers=providers
            )
            used = list(session.get_providers())
            log(f"session ready on {used} ({os.path.basename(model_path)})")
            return session, used
        except Exception as exc:  # noqa: BLE001 - try the next provider down
            last_error = exc
            # A stale/corrupt optimized-graph cache must not brick loading:
            # drop it and retry the same chain once.
            optimized = _optimized_cache_path(cache_dir, model_path, chain, config)
            if config.optimized_cache and os.path.isfile(optimized):
                try:
                    os.remove(optimized)
                    opts = session_options(ort, config, model_path, chain, cache_dir)
                    session = ort.InferenceSession(
                        source, sess_options=opts, providers=providers
                    )
                    used = list(session.get_providers())
                    log(f"session ready on {used} (optimized cache rebuilt)")
                    return session, used
                except Exception as retry_exc:  # noqa: BLE001
                    last_error = retry_exc
            if len(chain) == 1:
                break
            log(f"execution provider {chain[0]} failed ({exc}); falling back")
            chain = chain[1:]
    raise RuntimeError(f"could not create ONNX session for {model_path}: {last_error}")


def create_session(ort, model_path: str, config: RuntimeConfig, cache_dir: str,
                   hacks=None, label: str = "model"):
    """Create a session (see _try_create_session), applying the memory
    hacks to the weights first. Returns (session, providers_used,
    weight_source) where weight_source carries the honest load detail and
    the buffers that must stay alive with the session. A byte-source load
    that fails (e.g. external references the sidecar check missed) falls
    back to a plain path load."""
    source, keepalive, detail = _prepare_weight_source(
        model_path, hacks, label, memory=config.memory
    )
    try:
        session, used = _try_create_session(
            ort, source, model_path, config, cache_dir
        )
    except Exception as exc:  # noqa: BLE001
        if source == model_path:
            raise
        log(f"byte-source load failed for {label} ({exc}); falling back to path")
        detail += "; byte-source load failed, fell back to path load"
        session, used = _try_create_session(
            ort, model_path, model_path, config, cache_dir
        )
    return session, used, {"detail": detail, "keepalive": keepalive, "label": label}


# --------------------------------------------------------------------------
# Model resolution / download
# --------------------------------------------------------------------------

def _open(req: urllib.request.Request, *, timeout: int, label: str,
          attempts: int = 4):
    """urlopen with exponential backoff.

    A dropped TLS connection (WinError 10054 / ECONNRESET, proxy, VPN, or a
    briefly unavailable Hub) used to abort the whole local fallback. These
    are transient: retry before giving up. A definitive 4xx answer (a typo'd
    repo id, a repo that does not exist) is NOT transient: retrying it
    wastes minutes, so it raises immediately.
    """
    last: Exception | None = None
    for attempt in range(attempts):
        try:
            return urllib.request.urlopen(req, timeout=timeout)
        except urllib.error.HTTPError as exc:
            if exc.code == 429 or exc.code >= 500:
                exc.close()
                last = exc
            else:
                raise HubError(
                    f"{label} failed: the Hub answered HTTP {exc.code}. "
                    f"Check the model id (it must be a Hugging Face repo "
                    f"id, e.g. onnx-community/Qwen2.5-Coder-0.5B-Instruct), or pass "
                    f"--model with a local directory (see docs/local-inference.md)."
                ) from exc
            if attempt + 1 == attempts:
                break
            delay = 2 ** attempt
            log(f"{label} failed ({exc}); retrying in {delay}s "
                f"[{attempt + 1}/{attempts}]")
            time.sleep(delay)
        except (urllib.error.URLError, OSError, ValueError) as exc:
            last = exc
            if attempt + 1 == attempts:
                break
            delay = 2 ** attempt
            log(f"{label} failed ({exc}); retrying in {delay}s "
                f"[{attempt + 1}/{attempts}]")
            time.sleep(delay)
    assert last is not None
    if isinstance(last, ValueError):
        raise last
    raise HubError(
        f"{label} failed after {attempts} attempts ({last}). "
        f"Set HF_ENDPOINT to a reachable mirror, pass --model with a local "
        f"directory, or pre-download with huggingface-cli "
        f"(see docs/local-inference.md)."
    ) from last


def _download(url: str, dest: str) -> None:
    os.makedirs(os.path.dirname(dest), exist_ok=True)
    tmp = dest + ".part"
    req = urllib.request.Request(url, headers={"User-Agent": USER_AGENT})
    log(f"downloading {url}")
    with _open(req, timeout=DOWNLOAD_TIMEOUT, label=f"downloading {url}",
               attempts=3) as resp, open(tmp, "wb") as out:
        while True:
            chunk = resp.read(1024 * 256)
            if not chunk:
                break
            out.write(chunk)
    os.replace(tmp, dest)


# Weight-variant preference by precision policy. `auto` is resolved against
# the execution-provider class first: GPUs run 4-bit block-quantized matmuls
# natively (q4f16), CPUs are fastest with int8 dynamic quantization.
_VARIANT_FILES = {
    "q4": ("model_q4.onnx",),
    "q4f16": ("model_q4f16.onnx", "model_q4.onnx"),
    "int8": ("model_int8.onnx", "model_quantized.onnx"),
    "q8": ("model_quantized.onnx", "model_int8.onnx"),
    "fp16": ("model_fp16.onnx",),
    "fp32": ("model.onnx",),
}
_VARIANT_FALLBACK = (
    "model_quantized.onnx",
    "model_int8.onnx",
    "model_q4f16.onnx",
    "model_q4.onnx",
    "model_fp16.onnx",
    "model.onnx",
)


def variant_candidates(precision: str, gpu: bool) -> tuple[str, ...]:
    precision = (precision or "auto").lower()
    if precision == "auto":
        precision = "q4f16" if gpu else "int8"
    head = _VARIANT_FILES.get(precision, ())
    return head + tuple(name for name in _VARIANT_FALLBACK if name not in head)


def gpu_available(config: RuntimeConfig) -> bool:
    """Whether a GPU-class EP will plausibly serve this config. Used only to
    pick the weight variant to download; session creation still falls back."""
    if config.execution_providers:
        names = [EP_ALIASES.get(str(p).strip().lower(), str(p).strip())
                 for p in config.execution_providers]
        return any(ep in GPU_EPS for ep in names)
    try:
        import onnxruntime as ort

        return any(ep in GPU_EPS for ep in ort.get_available_providers())
    except Exception:  # noqa: BLE001 - prewarm without the runtime installed
        return False


# `onnx-community` appends `-ONNX` to converted repos, and Hugging Face
# answers HTTP 401 (not 404) when an unauthenticated client queries a repo
# name that does not exist. Try the canonical Hub repos when the short id fails.
_REPO_FALLBACKS: dict[str, tuple[str, ...]] = {
    "onnx-community/SmolLM2-135M-Instruct": (
        "onnx-community/SmolLM2-135M-Instruct-ONNX",
        "HuggingFaceTB/SmolLM2-135M-Instruct",
    ),
}


def _select_onnx_files(names: list[str], precision: str = "auto",
                       gpu: bool = False) -> set[str]:
    """Pick exactly one weight variant (plus its external-data sidecars) from
    a repo listing, per the precision policy."""
    onnx_files = [n for n in names if n.endswith(".onnx")]
    if not onnx_files:
        return set()
    by_base: dict[str, str] = {}
    for name in onnx_files:
        by_base.setdefault(os.path.basename(name), name)
    chosen = next(
        (by_base[cand] for cand in variant_candidates(precision, gpu)
         if cand in by_base),
        sorted(onnx_files)[0],
    )
    selected = {chosen}
    for ext in (f"{chosen}.data", f"{chosen}_data"):
        if ext in names:
            selected.add(ext)
    # Numbered external-data shards (model.onnx_data_1, ...) ride along.
    for name in names:
        if name.startswith(f"{chosen}_data") or name.startswith(f"{chosen}.data"):
            selected.add(name)
    return selected


def _hf_repo_candidates(repo: str) -> list[str]:
    candidates = [repo, *_REPO_FALLBACKS.get(repo, ())]
    if repo.startswith("onnx-community/") and not repo.endswith("-ONNX"):
        suffixed = f"{repo}-ONNX"
        if suffixed not in candidates:
            candidates.append(suffixed)
    return candidates


def _hf_wanted_files(repo: str, config: RuntimeConfig) -> list[str]:
    api = f"{HUB}/api/models/{repo}"
    req = urllib.request.Request(api, headers={"User-Agent": USER_AGENT})
    with _open(req, timeout=LIST_TIMEOUT,
               label=f"listing files for {repo}") as resp:
        data = json.loads(resp.read().decode("utf-8"))
    names = [s.get("rfilename", "") for s in data.get("siblings", [])]
    keep = {
        "tokenizer.json",
        "tokenizer_config.json",
        "config.json",
        "generation_config.json",
        "special_tokens_map.json",
        "added_tokens.json",
        "vocab.json",
        "merges.txt",
        "vocab.txt",
        "chat_template.jinja",
        "chat_template.json",
    }
    onnx_wanted = _select_onnx_files(
        names, config.precision, gpu_available(config)
    )
    wanted = [
        n
        for n in names
        if n in onnx_wanted or os.path.basename(n) in keep
    ]
    return sorted(set(wanted))


def _resolve_hf_repo(repo: str, config: RuntimeConfig) -> tuple[str, list[str]]:
    last_err: HubError | None = None
    for candidate in _hf_repo_candidates(repo):
        try:
            return candidate, _hf_wanted_files(candidate, config)
        except HubError as exc:
            last_err = exc
            if "HTTP 401" not in str(exc) and "HTTP 404" not in str(exc):
                raise
    assert last_err is not None
    raise last_err


def path_like(model: str) -> bool:
    """Whether `model` names a filesystem path rather than a Hub repo id."""
    return (
        model.startswith(("~", "/", "./", "../", ".." + os.sep))
        or (len(model) > 1 and model[1] == ":")  # Windows drive
    )


def find_onnx_file(model_dir: str, precision: str = "auto",
                   gpu: bool = False) -> str | None:
    """Best weight variant already on disk, per the precision policy. The
    same preference order drives downloads, so what was fetched is what
    loads (previously fp32 silently won over the quantized download)."""
    if not os.path.isdir(model_dir):
        return None
    found: dict[str, str] = {}
    for root, _dirs, files in os.walk(model_dir):
        depth = root[len(model_dir):].count(os.sep)
        if depth > 2:
            continue
        for name in files:
            if name.endswith(".onnx"):
                found.setdefault(name, os.path.join(root, name))
    if not found:
        return None
    for cand in variant_candidates(precision, gpu):
        if cand in found:
            return found[cand]
    return sorted(found.values())[0]


def _find_installed_local_model(cache_dir: str) -> str | None:
    """Locate an already-downloaded ONNX model on this machine when the Hub is unreachable."""
    roots = [
        cache_dir,
        os.path.expanduser("~/.cache/aigallery"),
    ]
    for base in roots:
        if not os.path.isdir(base):
            continue
        for root, dirs, files in os.walk(base):
            depth = root[len(base):].count(os.sep)
            if depth > 4:
                dirs[:] = []
                continue
            if "tokenizer.json" in files and find_onnx_file(root):
                return root
    return None


def resolve_model_dir(model: str, cache_dir: str,
                      config: RuntimeConfig | None = None) -> str:
    """Return a local directory containing the ONNX model + tokenizer."""
    config = config or RuntimeConfig()
    model = os.path.expanduser(model)
    if os.path.isdir(model):
        return model
    if os.path.isfile(model):
        return os.path.dirname(os.path.abspath(model))
    if path_like(model):
        raise RuntimeError(
            f"model directory {model!r} does not exist; it needs model.onnx "
            "and tokenizer.json"
        )
    parts = model.split("/")
    if (
        len(parts) != 2
        or not all(p.strip() for p in parts)
        or any(c.isspace() for c in model)
    ):
        raise RuntimeError(
            f"{model!r} is not a Hugging Face repo id (owner/name) or a local directory"
        )
    cache = os.path.join(cache_dir, model.replace("/", "--"))
    if find_onnx_file(cache, config.precision, gpu_available(config)) and os.path.isfile(
        os.path.join(cache, "tokenizer.json")
    ):
        return cache
    log(f"fetching model {model} into {cache}")
    try:
        resolved_repo, wanted = _resolve_hf_repo(model, config)
        if not any(n.endswith(".onnx") for n in wanted):
            raise RuntimeError(f"model {model!r} has no .onnx files")
        if "tokenizer.json" not in [os.path.basename(n) for n in wanted]:
            raise RuntimeError(f"model {model!r} has no tokenizer.json")
        for name in wanted:
            dest = os.path.join(cache, name)
            if not os.path.isfile(dest):
                _download(f"{HUB}/{resolved_repo}/resolve/main/{name}", dest)
    except HubError as exc:
        if model == DEFAULT_MODEL and HUB.startswith("https://"):
            fallback = _find_installed_local_model(cache_dir)
            if fallback:
                log(f"Hub unreachable ({exc}); using installed local model {fallback}")
                return fallback
        raise
    return cache


def prewarm(model: str, cache_dir: str,
            config: RuntimeConfig | None = None) -> str:
    """Download (or verify) a model without loading ONNX Runtime."""
    config = config or RuntimeConfig()
    model_dir = resolve_model_dir(model, cache_dir, config)
    if not find_onnx_file(model_dir, config.precision, gpu_available(config)):
        raise RuntimeError(f"no .onnx file in {model_dir}")
    if not os.path.isfile(os.path.join(model_dir, "tokenizer.json")):
        raise RuntimeError(f"no tokenizer.json in {model_dir}")
    return model_dir


# --------------------------------------------------------------------------
# Chat templates (string rendering for the common formats)
# --------------------------------------------------------------------------

def _content_text(content) -> str:
    if isinstance(content, str):
        return content
    if isinstance(content, list):
        return "".join(
            part.get("text", "") for part in content if isinstance(part, dict)
        )
    return ""


def _message_text(m: dict) -> str:
    text = _content_text(m.get("content", ""))
    calls = m.get("tool_calls")
    if isinstance(calls, list):
        rendered_calls = []
        for call in calls:
            if not isinstance(call, dict):
                continue
            fn = call.get("function") or {}
            name = fn.get("name")
            raw_args = fn.get("arguments", "{}")
            if isinstance(name, str) and name:
                try:
                    args = (
                        json.loads(raw_args)
                        if isinstance(raw_args, str)
                        else raw_args
                    )
                except ValueError:
                    args = {}
                payload = json.dumps({"name": name, "arguments": args})
                rendered_calls.append(f"<tool_call>{payload}</tool_call>")
        if rendered_calls:
            joined = "\n".join(rendered_calls)
            text = f"{text}\n{joined}".strip() if text else joined
    if m.get("role") == "tool":
        return f"<tool_response>\n{text}\n</tool_response>"
    return text


DEFAULT_STOP_STRINGS = (
    "<|im_end|>",
    "<|im_start|>",
    "<|eot_id|>",
    "<|end|>",
    "<|endoftext|>",
    "</local_inference>",
    "<local_inference>",
    "\nuser:",
    "\nUser:",
    "\nhuman:",
    "\nHuman:",
    "\nassistant:",
    "\nAssistant:",
)


def render_chat(messages: list[dict], template: str | None) -> str:
    if template and "<|im_start|>" in template:
        has_think = "<think>" in template
        parts = []
        for i, m in enumerate(messages):
            role = m.get("role", "user")
            if role == "tool":
                role = "user"
            content = _message_text(m)
            if i == 0 and role == "system" and has_think and "/no_think" not in content:
                content = f"/no_think\n{content}"
            parts.append(f"<|im_start|>{role}\n{content}<|im_end|>\n")
        if has_think:
            parts.append("<|im_start|>assistant\n<think>\n\n</think>\n\n")
        else:
            parts.append("<|im_start|>assistant\n")
        return "".join(parts)
    if template and "<|start_header_id|>" in template:
        parts = ["<|begin_of_text|>"]
        for m in messages:
            parts.append(
                f"<|start_header_id|>{m.get('role', 'user')}<|end_header_id|>\n\n"
                f"{_message_text(m)}<|eot_id|>"
            )
        parts.append("<|start_header_id|>assistant<|end_header_id|>\n\n")
        return "".join(parts)
    if template and "<|user|>" in template:
        parts = []
        for m in messages:
            role = m.get("role", "user")
            parts.append(f"<|{role}|>\n{_message_text(m)}<|end|>\n")
        parts.append("<|assistant|>\n")
        return "".join(parts)
    if template and "[INST]" in template:
        parts = []
        for m in messages:
            role = m.get("role", "user")
            text = _message_text(m)
            if role == "assistant":
                parts.append(f"{text} [/INST]")
            elif role == "system":
                parts.append(f"[INST] <<SYS>>\n{text}\n<</SYS>>\n\n")
            else:
                parts.append(f"[INST] {text} [/INST]")
        return "".join(parts)
    lines = [
        f"{m.get('role', 'user')}: {_message_text(m)}"
        for m in messages
    ]
    lines.append("assistant:")
    return "\n".join(lines)


# --------------------------------------------------------------------------
# Sampling
# --------------------------------------------------------------------------

@dataclass
class Sampling:
    temperature: float = 0.2
    top_p: float = 0.9
    top_k: int = 40
    min_p: float = 0.05
    repetition_penalty: float = 1.1
    frequency_penalty: float = 0.0
    presence_penalty: float = 0.0
    seed: int | None = None
    logit_bias: dict = field(default_factory=dict)

    @classmethod
    def from_request(cls, config: RuntimeConfig, req: dict) -> "Sampling":
        def num(key, default):
            value = req.get(key, default)
            return default if value is None else value

        bias = {}
        raw_bias = req.get("logit_bias")
        if isinstance(raw_bias, dict):
            for key, value in raw_bias.items():
                try:
                    bias[int(key)] = float(value)
                except (TypeError, ValueError):
                    continue
        return cls(
            temperature=float(num("temperature", config.temperature)),
            top_p=float(num("top_p", config.top_p)),
            top_k=int(num("top_k", config.top_k)),
            min_p=float(num("min_p", config.min_p)),
            repetition_penalty=float(
                num("repetition_penalty", config.repetition_penalty)
            ),
            frequency_penalty=float(
                num("frequency_penalty", config.frequency_penalty)
            ),
            presence_penalty=float(
                num("presence_penalty", config.presence_penalty)
            ),
            seed=req.get("seed", config.seed),
            logit_bias=bias,
        )


def sampling_distribution(np, logits, sampling: Sampling, generated: list[int]):
    """Full next-token distribution after penalties and truncation filters.

    Order follows current practice: repetition/frequency/presence penalties
    and logit bias first, then temperature, then top-k, min-p and top-p
    truncation, renormalized. Greedy (temperature <= 0) is a one-hot at the
    penalized argmax, which also makes speculative decoding exact.
    """
    scores = np.asarray(logits, dtype=np.float64).copy()
    if generated:
        if sampling.repetition_penalty and sampling.repetition_penalty != 1.0:
            window = generated[-64:]
            for token in set(window):
                if 0 <= token < scores.size:
                    scores[token] = (
                        scores[token] / sampling.repetition_penalty
                        if scores[token] > 0
                        else scores[token] * sampling.repetition_penalty
                    )
        if sampling.frequency_penalty or sampling.presence_penalty:
            counts: dict[int, int] = {}
            for token in generated:
                counts[token] = counts.get(token, 0) + 1
            for token, count in counts.items():
                if 0 <= token < scores.size:
                    scores[token] -= (
                        sampling.frequency_penalty * count
                        + sampling.presence_penalty
                    )
    for token, bias in sampling.logit_bias.items():
        if 0 <= token < scores.size:
            scores[token] += bias
    if sampling.temperature <= 0:
        probs = np.zeros_like(scores)
        probs[int(np.argmax(scores))] = 1.0
        return probs
    scores = scores / sampling.temperature
    scores -= scores.max()
    probs = np.exp(scores)
    probs /= probs.sum()
    if sampling.top_k and 0 < sampling.top_k < probs.size:
        threshold = np.partition(probs, probs.size - sampling.top_k)[
            probs.size - sampling.top_k
        ]
        probs = np.where(probs >= threshold, probs, 0.0)
    if sampling.min_p and sampling.min_p > 0:
        probs = np.where(probs >= sampling.min_p * probs.max(), probs, 0.0)
    if sampling.top_p and sampling.top_p < 1.0:
        order = np.argsort(-probs)
        cumulative = np.cumsum(probs[order])
        keep = cumulative - probs[order] < sampling.top_p
        mask = np.zeros_like(probs, dtype=bool)
        mask[order[keep]] = True
        probs = np.where(mask, probs, 0.0)
    total = probs.sum()
    if total <= 0:
        probs = np.zeros_like(probs)
        probs[int(np.argmax(scores))] = 1.0
        return probs
    return probs / total


def pick_token(np, logits, sampling: Sampling, generated: list[int], rng) -> int:
    probs = sampling_distribution(np, logits, sampling, generated)
    if sampling.temperature <= 0:
        return int(np.argmax(probs))
    return int(rng.choice(probs.size, p=probs))


# --------------------------------------------------------------------------
# Chat engine
# --------------------------------------------------------------------------

def _pair_kv_cache(past_names: list[str], output_names: list[str]):
    """Pair each ``past_key_values.*`` input with its ``present.*`` output.

    Exporters disagree on naming (``present.0.key`` vs
    ``present_key_values.0.key``); match on the layer/role suffix.
    """
    def suffix(name: str) -> str:
        for prefix in ("past_key_values.", "present_key_values.", "present."):
            if name.startswith(prefix):
                return name[len(prefix):]
        return name

    by_suffix = {suffix(name): name for name in output_names}
    pairs = []
    for past in past_names:
        present = by_suffix.get(suffix(past))
        if present is None:
            return []
        pairs.append((past, present))
    return pairs


def slice_past(past: dict, length: int) -> dict:
    """Copy of a KV cache truncated to `length` positions (seq dim is 2 in
    the standard [batch, heads, seq, head_dim] layout)."""
    out = {}
    for name, tensor in past.items():
        if getattr(tensor, "ndim", 0) >= 3 and tensor.shape[2] > length:
            out[name] = tensor[:, :, :length, :].copy()
        else:
            out[name] = tensor.copy() if hasattr(tensor, "copy") else tensor
    return out


def past_bytes(past: dict) -> int:
    return sum(int(getattr(t, "nbytes", 0)) for t in past.values())


class PrefixCache:
    """Radix-style KV reuse across turns: cached (token ids, KV) entries are
    matched by longest common prefix and sliced to the shared length, so a
    follow-up turn re-prefills only what changed. Byte-capped LRU.

    With `persist_path` set, entries survive restarts: loaded at startup
    (keyed by model id + config hash, corrupt/mismatched files ignored)
    and saved on insert (throttled) and on shutdown. KV buffers are
    handed to the memory hacks for protection when entries land."""

    PERSIST_INTERVAL_S = 5.0

    def __init__(self, max_entries: int, max_mb: int, hacks=None,
                 persist_path: str | None = None, model_id: str = "",
                 config_hash: str = ""):
        self.max_entries = max(0, max_entries)
        self.max_bytes = max(0, max_mb) * 1024 * 1024
        self.entries: OrderedDict[tuple, dict] = OrderedDict()
        self.hits = 0
        self.tokens_saved = 0
        self.hacks = hacks
        self.persist_path = persist_path
        self.model_id = model_id
        self.config_hash = config_hash
        self._dirty = 0
        self._last_persist = 0.0
        if persist_path and self.max_entries:
            self._load_persisted()

    def lookup(self, ids: list[int]):
        if not self.max_entries or not self.entries:
            return None, 0
        best_key, best_len = None, 0
        for key in self.entries:
            limit = min(len(key), len(ids) - 1)  # always prefill >= 1 token
            length = 0
            while length < limit and key[length] == ids[length]:
                length += 1
            if length > best_len:
                best_key, best_len = key, length
        if best_key is None or best_len < 16:
            return None, 0
        self.entries.move_to_end(best_key)
        self.hits += 1
        self.tokens_saved += best_len
        return slice_past(self.entries[best_key], best_len), best_len

    def _evict(self) -> None:
        while len(self.entries) > self.max_entries or (
            self.max_bytes
            and sum(past_bytes(p) for p in self.entries.values()) > self.max_bytes
            and len(self.entries) > 1
        ):
            self.entries.popitem(last=False)

    def _protect(self, past: dict) -> None:
        if self.hacks is None:
            return
        try:
            self.hacks.protect_buffers(list(past.values()), "prefix-cache")
        except Exception as exc:  # noqa: BLE001 - protection is best-effort
            log(f"prefix-cache protection failed ({exc}); continuing")

    def store(self, ids: list[int], past: dict) -> None:
        if not self.max_entries or not past or len(ids) < 16:
            return
        key = tuple(ids)
        self.entries[key] = slice_past(past, len(ids))
        self.entries.move_to_end(key)
        self._evict()
        if key in self.entries:
            self._protect(self.entries[key])
        self._dirty += 1
        self.persist()

    # -- persistence --------------------------------------------------------
    def _serialized(self) -> list[dict]:
        entries = []
        for ids, past in self.entries.items():
            tensors = {}
            for name, tensor in past.items():
                tensors[name] = {
                    "shape": [int(d) for d in tensor.shape],
                    "dtype": str(tensor.dtype),
                    "data": tensor.tobytes(),
                }
            entries.append({"ids": [int(i) for i in ids], "tensors": tensors})
        return entries

    def persist(self, force: bool = False) -> None:
        """Save entries to disk when dirty; throttled on insert, forced on
        shutdown. Failures never affect the in-memory cache."""
        if not self.persist_path or not self.max_entries:
            return
        if not force and (
            not self._dirty
            or time.monotonic() - self._last_persist < self.PERSIST_INTERVAL_S
        ):
            return
        try:
            os.makedirs(os.path.dirname(self.persist_path), exist_ok=True)
            save_prefix_cache(
                self.persist_path,
                self._serialized(),
                self.model_id,
                self.config_hash,
                self.max_bytes,  # 0 = unlimited, matching store()
            )
            self._dirty = 0
            self._last_persist = time.monotonic()
        except Exception as exc:  # noqa: BLE001
            log(f"prefix-cache persist failed ({exc}); continuing in memory")

    def _load_persisted(self) -> None:
        try:
            import numpy as np

            if self.hacks is not None and os.path.exists(self.persist_path):
                try:
                    self.hacks.prefetch_path(self.persist_path)
                except Exception:  # noqa: BLE001
                    pass
            loaded = load_prefix_cache(
                self.persist_path,
                self.model_id,
                self.config_hash,
                self.max_bytes,
            )
            if not loaded:
                return
            for entry in loaded:
                ids = [int(i) for i in entry["ids"]]
                past = {}
                for name, tensor in entry["tensors"].items():
                    array = np.frombuffer(
                        tensor["data"], dtype=np.dtype(tensor["dtype"])
                    ).reshape(tensor["shape"]).copy()
                    past[name] = array
                if len(ids) >= 16 and past:
                    self.entries[tuple(ids)] = past
            self._evict()
            for past in self.entries.values():
                self._protect(past)
            if self.entries:
                log(f"prefix cache restored {len(self.entries)} entries "
                    f"from {self.persist_path}")
        except Exception as exc:  # noqa: BLE001 - corrupt cache is ignored
            log(f"persisted prefix cache ignored ({exc})")
            self.entries.clear()

    def stats(self) -> dict:
        return {
            "entries": len(self.entries),
            "hits": self.hits,
            "tokens_saved": self.tokens_saved,
            "bytes": sum(past_bytes(p) for p in self.entries.values()),
        }


class OnnxEngine:
    """One chat model session: KV-cached decoding, chunked prefill, prefix
    cache, optional speculative decoding via a draft engine."""

    def __init__(self, model_dir: str, config: RuntimeConfig | None = None,
                 cache_dir: str | None = None, model_id: str = "",
                 hacks=None, config_hash: str = "",
                 persist_prefix_cache: bool = False, label: str = "chat"):
        import numpy as np
        import onnxruntime as ort
        self.np = np
        self.config = config or RuntimeConfig()
        self.cache_dir = cache_dir or default_cache_dir()
        self.model_id = model_id or model_dir
        self.model_dir = model_dir
        self.hacks = hacks
        model_path = find_onnx_file(
            model_dir, self.config.precision, gpu_available(self.config)
        )
        if model_path is None:
            raise RuntimeError(f"no .onnx file in {model_dir}")
        self.model_path = model_path
        self.variant = os.path.basename(model_path)
        tokenizer_path = os.path.join(model_dir, "tokenizer.json")
        if not os.path.isfile(tokenizer_path):
            # Variant subdirectories (onnx/) keep the tokenizer at the root;
            # a direct .onnx path may keep it beside the weights.
            alt = os.path.join(os.path.dirname(model_path), "tokenizer.json")
            tokenizer_path = alt if os.path.isfile(alt) else tokenizer_path
        if hacks is not None and os.path.isfile(tokenizer_path):
            try:
                hacks.prefetch_path(tokenizer_path)
            except Exception:  # noqa: BLE001 - prefetch is best-effort
                pass
        self.session, self.providers, self.weight_source = create_session(
            ort, model_path, self.config, self.cache_dir,
            hacks=hacks, label=label,
        )
        if not os.path.isfile(tokenizer_path):
            raise RuntimeError(f"no tokenizer.json in {model_dir}")
        self.tokenizer = load_tokenizer(tokenizer_path)
        self.input_names = [i.name for i in self.session.get_inputs()]
        self.output_names = [o.name for o in self.session.get_outputs()]
        past_names = [n for n in self.input_names if n.startswith("past")]
        self.kv_pairs = _pair_kv_cache(past_names, self.output_names)
        self.has_cache = bool(self.kv_pairs)
        self.chat_template = self._load_chat_template(model_dir)
        self.eos_ids = self._load_eos_ids(model_dir)
        self.prefix_cache = PrefixCache(
            self.config.prefix_cache_entries if self.config.prefix_cache else 0,
            self.config.prefix_cache_mb,
            hacks=hacks,
            # Only the main chat engine owns the persisted file; a draft
            # engine keyed by a different model id must not overwrite it.
            persist_path=(
                os.path.join(self.cache_dir, "prefix-cache.bin")
                if persist_prefix_cache else None
            ),
            model_id=self.model_id,
            config_hash=config_hash,
        )
        # Some exports (onnx-community Qwen2.5 int8: attn_mask_reformat
        # Expand) only accept multi-token input when it is the whole
        # sequence (prefill) or a single decode token; a multi-token
        # chunk on top of a KV past fails with "invalid expand shape"
        # because the mask Expand cannot broadcast chunk_len -> total.
        # Detected on first failure, then chunked prefill / prefix reuse
        # / speculative verify fall back (see forward()).
        self.multi_token_past_supported = True
        self.stats = {
            "requests": 0,
            "prompt_tokens": 0,
            "generated_tokens": 0,
            "decode_seconds": 0.0,
            "speculative_proposed": 0,
            "speculative_accepted": 0,
        }
        if self.config.warmup:
            self._warmup()

    def close(self) -> None:
        """Release the ORT session deterministically. On Windows the
        session keeps model files open, so deletion (temp dirs, model
        cache eviction) fails with WinError 32 until it is dropped;
        POSIX unlink-while-open masked this. Idempotent."""
        self.session = None
        self.tokenizer = None
        gc.collect()

    # -- metadata -----------------------------------------------------------
    def _load_chat_template(self, model_dir: str) -> str | None:
        for name in ("chat_template.jinja", "chat_template.json"):
            path = os.path.join(model_dir, name)
            if os.path.isfile(path):
                try:
                    with open(path, encoding="utf-8") as fh:
                        text = fh.read()
                    if name.endswith(".json"):
                        data = json.loads(text)
                        if isinstance(data, dict):
                            return data.get("chat_template") or text
                    return text
                except (OSError, ValueError):
                    pass
        path = os.path.join(model_dir, "tokenizer_config.json")
        if os.path.isfile(path):
            try:
                with open(path, encoding="utf-8") as fh:
                    data = json.load(fh)
                template = data.get("chat_template")
                if isinstance(template, str):
                    return template
            except (OSError, ValueError):
                pass
        return None

    def _load_eos_ids(self, model_dir: str) -> set[int]:
        ids: set[int] = set()
        for name in ("generation_config.json", "config.json",
                     "special_tokens_map.json", "tokenizer_config.json"):
            path = os.path.join(model_dir, name)
            if not os.path.isfile(path):
                continue
            try:
                with open(path, encoding="utf-8") as fh:
                    data = json.load(fh)
            except (OSError, ValueError):
                continue
            raw = data.get("eos_token_id")
            if isinstance(raw, int):
                ids.add(raw)
            elif isinstance(raw, list):
                ids.update(i for i in raw if isinstance(i, int))
            eos_token = data.get("eos_token")
            if isinstance(eos_token, str):
                token_id = self.tokenizer.token_to_id(eos_token)
                if token_id is not None:
                    ids.add(token_id)
            elif isinstance(eos_token, dict):
                token_id = self.tokenizer.token_to_id(eos_token.get("content", ""))
                if token_id is not None:
                    ids.add(token_id)
        for token in ("<|im_end|>", "<|eot_id|>", "<|end|>", "<|endoftext|>",
                      "</s>", "<eos>"):
            token_id = self.tokenizer.token_to_id(token)
            if token_id is not None:
                ids.add(token_id)
        return ids

    def _warmup(self) -> None:
        try:
            ids = self.encode("warmup")
            if ids:
                self.forward([], ids[:1], {}, 0)
        except Exception as exc:  # noqa: BLE001 - warmup must never fail load
            log(f"warmup skipped: {exc}")

    # -- tokenizer ----------------------------------------------------------
    def encode(self, text: str) -> list[int]:
        return self.tokenizer.encode(text).ids

    def decode(self, ids: list[int]) -> str:
        return self.tokenizer.decode(ids, skip_special_tokens=False)

    # -- forward ------------------------------------------------------------
    def _empty_past(self) -> dict:
        np = self.np
        past = {}
        shapes = {i.name: i.shape for i in self.session.get_inputs()}
        types = {i.name: i.type for i in self.session.get_inputs()}
        for past_name, _ in self.kv_pairs:
            shape = []
            for dim in shapes.get(past_name, [1, 1, 0, 1]):
                shape.append(dim if isinstance(dim, int) and dim > 0 else 1)
            if len(shape) >= 3:
                shape[2] = 0
            dtype = np.float16 if "float16" in str(types.get(past_name)) else np.float32
            past[past_name] = np.zeros(shape, dtype=dtype)
        return past

    def forward(self, prefix_ids: list[int], chunk_ids: list[int], past: dict,
                past_len: int, want_logits: bool = True):
        """Run `chunk_ids` after `prefix_ids`, with the multi-token-on-past
        fallback for graphs whose mask Expand rejects it (see __init__)."""
        if (
            self.has_cache and past_len > 0 and len(chunk_ids) > 1
            and not self.multi_token_past_supported
        ):
            return self._forward_fallback(
                prefix_ids, chunk_ids, past, past_len, want_logits
            )
        try:
            return self._forward_once(
                prefix_ids, chunk_ids, past, past_len, want_logits
            )
        except Exception as exc:  # noqa: BLE001 - re-raised unless known shape bug
            if not (
                self.has_cache and past_len > 0 and len(chunk_ids) > 1
                and "expand" in str(exc).lower()
            ):
                raise
            self.multi_token_past_supported = False
            log(
                "graph rejects multi-token input on a KV past "
                f"({exc}); disabling chunked prefill/prefix reuse for "
                "this model and falling back"
            )
            return self._forward_fallback(
                prefix_ids, chunk_ids, past, past_len, want_logits
            )

    def _forward_fallback(self, prefix_ids, chunk_ids, past, past_len,
                          want_logits):
        # Large chunk = prefill continuation: one single-shot re-prefill
        # of prefix+chunk (seq == total, which the graph accepts) beats
        # hundreds of decode steps. Small chunk = speculative verify:
        # feed token by token, collecting every row.
        if len(chunk_ids) >= 32 and len(prefix_ids) == past_len:
            rows, new_past = self._forward_once(
                [], prefix_ids + chunk_ids, {}, 0, want_logits
            )
            if rows is not None:
                rows = rows[past_len:past_len + len(chunk_ids)]
            return rows, new_past
        rows = []
        for i, token in enumerate(chunk_ids):
            row, past = self._forward_once(
                prefix_ids + chunk_ids[:i], [token], past, past_len + i,
                want_logits,
            )
            if row is not None:
                rows.append(row[-1])
        if not want_logits:
            return None, past
        return self.np.asarray(rows, dtype=self.np.float32), past

    def _forward_once(self, prefix_ids: list[int], chunk_ids: list[int],
                      past: dict, past_len: int, want_logits: bool = True):
        """Run `chunk_ids` after `prefix_ids` (already in `past` when the
        model has a KV cache). Returns (logits rows for chunk positions or
        None, new past). Non-final prefill chunks skip the logits output so
        the LM head does not run over the whole prompt."""
        np = self.np
        if self.has_cache:
            step = chunk_ids
            offset = past_len
        else:
            step = prefix_ids + chunk_ids
            offset = len(prefix_ids)
        feeds: dict = {}
        ids = np.asarray([step], dtype=np.int64)
        total = offset + len(chunk_ids) if self.has_cache else len(step)
        for name in self.input_names:
            if name == "input_ids":
                feeds[name] = ids
            elif name == "attention_mask":
                feeds[name] = np.ones((1, total), dtype=np.int64)
            elif name == "position_ids":
                start = offset if self.has_cache else 0
                feeds[name] = np.arange(
                    start, start + len(step), dtype=np.int64
                )[None, :]
            elif name == "cache_position":
                feeds[name] = np.arange(
                    offset, offset + len(chunk_ids), dtype=np.int64
                )
            elif name.startswith("past"):
                feeds[name] = past.get(name)
                if feeds[name] is None:
                    feeds[name] = self._empty_past()[name]
            elif name == "token_type_ids":
                feeds[name] = np.zeros_like(ids)
            elif name in ("num_logits_to_keep", "logits_to_keep"):
                feeds[name] = np.asarray([1 if want_logits else 0], dtype=np.int64)
            else:
                raise RuntimeError(
                    f"unsupported model input {name!r}; this exporter layout "
                    "is not handled by the local server"
                )
        outputs_wanted = None
        if self.has_cache and not want_logits:
            outputs_wanted = [present for _, present in self.kv_pairs]
        results = self.session.run(outputs_wanted, feeds)
        by_name = dict(zip(outputs_wanted or self.output_names, results))
        new_past = {
            past_name: by_name[present]
            for past_name, present in self.kv_pairs
            if present in by_name
        } or past
        if not want_logits:
            return None, new_past
        logits = by_name.get("logits")
        if logits is None:
            logits = results[0]
        rows = np.asarray(logits, dtype=np.float32)[0]
        if not self.has_cache:
            rows = rows[offset:offset + len(chunk_ids)]
        return rows, new_past

    def _truncate_prompt(self, prompt_ids: list[int], max_tokens: int) -> list[int]:
        limit = self.config.context_length
        if not limit or len(prompt_ids) + max_tokens <= limit:
            return prompt_ids
        keep = max(64, limit - max_tokens)
        if len(prompt_ids) <= keep:
            return prompt_ids
        # Attention-sink truncation: keep the head (system prompt) and the
        # most recent tail; drop the middle.
        head = min(256, keep // 4)
        log(f"prompt truncated {len(prompt_ids)} -> {keep} tokens "
            f"(context_length={limit})")
        return prompt_ids[:head] + prompt_ids[-(keep - head):]

    def generate_tokens(self, prompt_ids: list[int], max_tokens: int,
                        sampling: Sampling, draft: "OnnxEngine | None" = None):
        np = self.np
        rng = np.random.default_rng(sampling.seed)
        ids = self._truncate_prompt(list(prompt_ids), max_tokens)
        self.stats["requests"] += 1
        self.stats["prompt_tokens"] += len(ids)
        started = time.monotonic()
        generated: list[int] = []

        past: dict = {}
        fed = 0
        if (self.has_cache and self.config.prefix_cache
                and self.multi_token_past_supported):
            cached, reused = self.prefix_cache.lookup(ids)
            if cached is not None:
                past, fed = cached, reused
        # Chunked prefill; only the last chunk needs logits.
        chunk_size = (self.config.chunked_prefill_tokens
                      if self.multi_token_past_supported else 0) or len(ids)
        pending = None
        while fed < len(ids):
            chunk = ids[fed:fed + chunk_size]
            last = fed + len(chunk) >= len(ids)
            rows, past = self.forward(
                ids[:fed], chunk, past, fed, want_logits=last
            )
            fed += len(chunk)
            if last:
                pending = rows[-1]
        if pending is None:  # empty prompt guard
            rows, past = self.forward([], [0], past, 0)
            pending = rows[-1]
            fed = 1
            ids = [0]

        use_draft = (
            draft is not None
            and self.config.speculative_tokens > 0
            and draft.tokenizer.get_vocab_size() == self.tokenizer.get_vocab_size()
        )
        draft_state = None
        if use_draft:
            draft_state = draft._sync_state(ids)

        try:
            while len(generated) < max_tokens:
                if use_draft and len(generated) + 1 < max_tokens:
                    produced, pending, past, draft_state = self._speculative_round(
                        draft, draft_state, ids, generated, pending, past,
                        sampling, rng,
                    )
                    for token in produced:
                        if len(generated) >= max_tokens:
                            break
                        generated.append(token)
                        ids.append(token)
                        yield token
                        if token in self.eos_ids:
                            return
                    continue
                token = pick_token(np, pending, sampling, generated, rng)
                generated.append(token)
                ids.append(token)
                yield token
                if token in self.eos_ids or len(generated) >= max_tokens:
                    return
                rows, past = self.forward(ids[:-1], [token], past, len(ids) - 1)
                pending = rows[-1]
        finally:
            self.stats["generated_tokens"] += len(generated)
            self.stats["decode_seconds"] += max(0.0, time.monotonic() - started)
            if self.has_cache and self.config.prefix_cache:
                # `past` covers ids up to the last fed token; store exactly
                # that prefix so slicing math stays honest.
                fed_ids = ids[:len(ids) - (1 if generated else 0)] \
                    if not use_draft else ids[:len(ids) - 1]
                if len(fed_ids) >= 16:
                    self.prefix_cache.store(fed_ids, slice_past(past, len(fed_ids)))

    def _sync_state(self, ids: list[int]):
        """(past, pending_logits) for this engine over `ids`, for draft use."""
        past: dict = {}
        fed = 0
        chunk_size = (self.config.chunked_prefill_tokens
                      if self.multi_token_past_supported else 0) or len(ids)
        pending = None
        while fed < len(ids):
            chunk = ids[fed:fed + chunk_size]
            last = fed + len(chunk) >= len(ids)
            rows, past = self.forward(ids[:fed], chunk, past, fed, want_logits=last)
            fed += len(chunk)
            if last:
                pending = rows[-1]
        return past, pending

    def _speculative_round(self, draft, draft_state, ids, generated, pending,
                           past, sampling, rng):
        """One draft-propose / target-verify round with exact rejection
        sampling. Returns (produced tokens, pending, past, draft_state);
        `ids`/`generated` are not mutated here."""
        np = self.np
        k = self.config.speculative_tokens
        draft_past, draft_pending = draft_state
        proposals: list[int] = []
        draft_probs = []
        draft_generated = list(generated)
        for _ in range(k):
            q = sampling_distribution(np, draft_pending, sampling, draft_generated)
            token = int(np.argmax(q)) if sampling.temperature <= 0 else int(
                rng.choice(q.size, p=q)
            )
            proposals.append(token)
            draft_probs.append(q)
            draft_generated.append(token)
            rows, draft_past = draft.forward(
                ids + proposals[:-1], [token], draft_past,
                len(ids) + len(proposals) - 1,
            )
            draft_pending = rows[-1]
        # Verify all proposals in one target forward.
        rows, past = self.forward(ids, proposals, past, len(ids))
        target_logits = [pending] + [rows[i] for i in range(k - 1)]
        produced: list[int] = []
        accepted = 0
        for i, token in enumerate(proposals):
            p = sampling_distribution(
                np, target_logits[i], sampling, generated + produced
            )
            q = draft_probs[i]
            ratio = 1.0 if q[token] <= 0 else min(1.0, p[token] / q[token])
            if rng.random() < ratio:
                produced.append(token)
                accepted += 1
                continue
            residual = np.maximum(0.0, p - q)
            total = residual.sum()
            corrected = (
                int(rng.choice(residual.size, p=residual / total))
                if total > 0 else int(np.argmax(p))
            )
            produced.append(corrected)
            break
        else:
            bonus_p = sampling_distribution(
                np, rows[k - 1], sampling, generated + produced
            )
            bonus = int(np.argmax(bonus_p)) if sampling.temperature <= 0 else int(
                rng.choice(bonus_p.size, p=bonus_p)
            )
            produced.append(bonus)
        self.stats["speculative_proposed"] += k
        self.stats["speculative_accepted"] += accepted
        # Roll both caches back to the accepted prefix, then feed the final
        # produced token so the invariant (past covers all ids, pending
        # predicts next) holds again.
        base = len(ids)
        past = slice_past(past, base + accepted) if self.has_cache else past
        draft_past = (
            slice_past(draft_past, base + accepted) if draft.has_cache else draft_past
        )
        final = produced[-1]
        rows, past = self.forward(
            ids + produced[:-1], [final], past, base + len(produced) - 1
        )
        pending = rows[-1]
        drows, draft_past = draft.forward(
            ids + produced[:-1], [final], draft_past, base + len(produced) - 1
        )
        return produced, pending, past, (draft_past, drows[-1])

    def runtime_info(self) -> dict:
        decode = self.stats["decode_seconds"]
        return {
            "providers": self.providers,
            "variant": self.variant,
            "weight_source": self.weight_source["detail"],
            "threads": self.config.intra_threads or physical_cores(),
            "graph_optimization": self.config.graph_optimization,
            "kv_cache": self.has_cache,
            "prefix_cache": self.prefix_cache.stats(),
            "requests": self.stats["requests"],
            "prompt_tokens": self.stats["prompt_tokens"],
            "generated_tokens": self.stats["generated_tokens"],
            "tokens_per_second": (
                round(self.stats["generated_tokens"] / decode, 2) if decode else None
            ),
            "speculative": {
                "proposed": self.stats["speculative_proposed"],
                "accepted": self.stats["speculative_accepted"],
            },
        }


# --------------------------------------------------------------------------
# Embeddings + reranking
# --------------------------------------------------------------------------

# Per-family pooling/prefix presets. Pooling the wrong way (mean over a
# CLS-trained encoder) silently destroys retrieval quality, and BGE/E5/Nomic
# models are trained with asymmetric query/passage instructions.
EMBEDDING_PRESETS = (
    # (model-id substring, pooling, query prefix, passage prefix)
    ("bge-", "cls", "Represent this sentence for searching relevant passages: ", ""),
    ("mxbai", "cls", "Represent this sentence for searching relevant passages: ", ""),
    ("snowflake", "cls", "Represent this sentence for searching relevant passages: ", ""),
    ("e5-", "mean", "query: ", "passage: "),
    ("nomic", "mean", "search_query: ", "search_document: "),
    ("granite-embedding", "cls", "", ""),
    ("minilm", "mean", "", ""),
    ("gte-", "cls", "", ""),
)


def embedding_preset(model_id: str, config: RuntimeConfig):
    pooling, query_prefix, passage_prefix = "mean", "", ""
    lowered = model_id.lower()
    for needle, pool, qp, pp in EMBEDDING_PRESETS:
        if needle in lowered:
            pooling, query_prefix, passage_prefix = pool, qp, pp
            break
    if config.embedding_pooling and config.embedding_pooling != "auto":
        pooling = config.embedding_pooling
    if config.embedding_query_prefix is not None:
        query_prefix = config.embedding_query_prefix.strip()
        if config.embedding_query_prefix and not query_prefix:
            query_prefix = ""
        elif query_prefix and not query_prefix.endswith((" ", ":")):
            query_prefix += " "
    if config.embedding_passage_prefix is not None:
        passage_prefix = config.embedding_passage_prefix.strip()
        if passage_prefix and not passage_prefix.endswith((" ", ":")):
            passage_prefix += " "
    return pooling, query_prefix, passage_prefix


class EmbeddingEngine:
    """Encoder session: length-sorted token-budget batching, preset pooling,
    Matryoshka truncation, L2-normalized output."""

    def __init__(self, model_dir: str, config: RuntimeConfig | None = None,
                 cache_dir: str | None = None, model_id: str = "",
                 hacks=None):
        import numpy as np
        import onnxruntime as ort

        self.np = np
        self.config = config or RuntimeConfig()
        self.cache_dir = cache_dir or default_cache_dir()
        self.model_id = model_id or model_dir
        self.hacks = hacks
        self.pinned_staging = False
        model_path = find_onnx_file(
            model_dir, self.config.precision, gpu_available(self.config)
        )
        if model_path is None:
            raise RuntimeError(f"no .onnx file in {model_dir}")
        self.variant = os.path.basename(model_path)
        tokenizer_path = os.path.join(model_dir, "tokenizer.json")
        if hacks is not None and os.path.isfile(tokenizer_path):
            try:
                hacks.prefetch_path(tokenizer_path)
            except Exception:  # noqa: BLE001 - prefetch is best-effort
                pass
        # label="embedding": weights get protect_buffers (index protection).
        self.session, self.providers, self.weight_source = create_session(
            ort, model_path, self.config, self.cache_dir,
            hacks=hacks, label="embedding",
        )
        if not os.path.isfile(tokenizer_path):
            raise RuntimeError(f"no tokenizer.json in {model_dir}")
        self.tokenizer = load_tokenizer(tokenizer_path)
        self.input_names = [i.name for i in self.session.get_inputs()]
        self.pooling, self.query_prefix, self.passage_prefix = embedding_preset(
            self.model_id, self.config
        )
        self.dimensions: int | None = None
        if self.config.warmup:
            try:
                self.embed(["warmup"], kind="passage")
            except Exception as exc:  # noqa: BLE001
                log(f"embedding warmup skipped: {exc}")

    def close(self) -> None:
        """Release the ORT session deterministically (Windows file
        handles; see OnnxEngine.close). Idempotent."""
        self.session = None
        self.tokenizer = None
        gc.collect()

    def _encode_batch(self, texts: list[str]):
        np = self.np
        max_len = self.config.embedding_max_length or 512
        encodings = [self.tokenizer.encode(t) for t in texts]
        rows = [enc.ids[:max_len] or [0] for enc in encodings]
        width = max(len(r) for r in rows)
        pad_id = self.tokenizer.token_to_id("[PAD]") or 0
        input_ids = np.full((len(rows), width), pad_id, dtype=np.int64)
        attention = np.zeros((len(rows), width), dtype=np.int64)
        for i, row in enumerate(rows):
            input_ids[i, :len(row)] = row
            attention[i, :len(row)] = 1
        feeds = {}
        for name in self.input_names:
            if name == "input_ids":
                feeds[name] = input_ids
            elif name == "attention_mask":
                feeds[name] = attention
            elif name == "token_type_ids":
                feeds[name] = np.zeros_like(input_ids)
            elif name == "position_ids":
                feeds[name] = np.arange(width, dtype=np.int64)[None, :].repeat(
                    len(rows), axis=0
                )
            else:
                raise RuntimeError(f"unsupported embedding model input {name!r}")
        feeds, pinned = self._stage_pinned(feeds)
        try:
            outputs = self.session.run(None, feeds)
        finally:
            if pinned is not None:
                try:
                    pinned.close()
                except Exception:  # noqa: BLE001
                    pass
        names = [o.name for o in self.session.get_outputs()]
        hidden = None
        for preferred in ("last_hidden_state", "sentence_embedding",
                          "pooler_output", "embeddings"):
            if preferred in names:
                hidden = outputs[names.index(preferred)]
                break
        if hidden is None:
            hidden = outputs[0]
        hidden = np.asarray(hidden, dtype=np.float32)
        if hidden.ndim == 2:
            pooled = hidden
        elif self.pooling == "cls":
            pooled = hidden[:, 0, :]
        elif self.pooling == "last":
            lengths = attention.sum(axis=1).astype(int) - 1
            pooled = hidden[np.arange(len(rows)), np.maximum(lengths, 0), :]
        else:  # mean over real tokens
            mask = attention[:, :, None].astype(np.float32)
            pooled = (hidden * mask).sum(axis=1) / np.maximum(
                mask.sum(axis=1), 1e-9
            )
        return pooled

    def _stage_pinned(self, feeds: dict):
        """Copy CUDA inputs through a GPU pinned staging buffer so the
        host->device transfer is DMA-able. Other providers (DirectML,
        CPU, ...) keep the session resident and feed plain arrays; the
        pinned hack's status detail says so. Returns (feeds, buffer)."""
        np = self.np
        if self.hacks is None or "CUDAExecutionProvider" not in self.providers:
            return feeds, None
        if _explicitly_off(self.config.memory, "gpu_pinned_memory"):
            return feeds, None
        arrays = [(k, v) for k, v in feeds.items() if hasattr(v, "nbytes")]
        total = sum(v.nbytes for _, v in arrays)
        if not total:
            return feeds, None
        try:
            pinned = self.hacks.gpu_pinned_alloc(total)
        except Exception as exc:  # noqa: BLE001
            log(f"gpu pinned alloc failed ({exc}); feeding plain arrays")
            return feeds, None
        if pinned is None or not hasattr(pinned, "numpy_view"):
            # No staging view: holding pinned memory we cannot feed
            # through would be pure waste, so release it.
            if pinned is not None:
                try:
                    pinned.close()
                except Exception:  # noqa: BLE001
                    pass
            return feeds, None
        try:
            view = pinned.numpy_view("uint8")
            staged = dict(feeds)
            offset = 0
            for name, array in arrays:
                chunk = view[offset:offset + array.nbytes]
                offset += array.nbytes
                target = chunk.view(array.dtype).reshape(array.shape)
                target[...] = array
                staged[name] = target
            self.pinned_staging = True
            return staged, pinned
        except Exception as exc:  # noqa: BLE001
            log(f"gpu pinned staging failed ({exc}); feeding plain arrays")
            try:
                pinned.close()
            except Exception:  # noqa: BLE001
                pass
            return feeds, None

    def embed(self, texts: list[str], kind: str = "passage",
              dimensions: int = 0):
        """Normalized embeddings as a float32 array [len(texts), dim]."""
        np = self.np
        prefix = self.query_prefix if kind == "query" else self.passage_prefix
        prepared = [prefix + t if prefix else t for t in texts]
        # Length-sorted batches under a token budget: padding waste is the
        # dominant cost when chunk lengths vary.
        order = sorted(range(len(prepared)), key=lambda i: len(prepared[i]))
        budget = self.config.embedding_batch_tokens or 8192
        results: list = [None] * len(prepared)
        batch: list[int] = []
        batch_max = 0
        batches: list[list[int]] = []
        for index in order:
            length = max(1, len(prepared[index]) // 4)
            if batch and max(batch_max, length) * (len(batch) + 1) > budget:
                batches.append(batch)
                batch, batch_max = [], 0
            batch.append(index)
            batch_max = max(batch_max, length)
        if batch:
            batches.append(batch)
        for batch in batches:
            pooled = self._encode_batch([prepared[i] for i in batch])
            for row, index in enumerate(batch):
                results[index] = pooled[row]
        matrix = np.stack(results).astype(np.float32)
        dims = dimensions or self.config.embedding_dimensions
        if dims and 0 < dims < matrix.shape[1]:
            # Matryoshka truncation: keep the leading dimensions, then
            # renormalize so cosine geometry survives.
            matrix = matrix[:, :dims]
        norms = np.linalg.norm(matrix, axis=1, keepdims=True)
        matrix = matrix / np.maximum(norms, 1e-12)
        self.dimensions = int(matrix.shape[1])
        return matrix

    def runtime_info(self) -> dict:
        return {
            "providers": self.providers,
            "variant": self.variant,
            "weight_source": self.weight_source["detail"],
            "pooling": self.pooling,
            "dimensions": self.dimensions,
            # The session stays loaded for the process lifetime (residency
            # on DirectML/other EPs); CUDA additionally stages inputs
            # through pinned memory when the hack is effective.
            "resident_session": True,
            "pinned_staging": self.pinned_staging,
        }


class RerankEngine:
    """Cross-encoder scoring for /v1/rerank (query, document) pairs."""

    def __init__(self, model_dir: str, config: RuntimeConfig,
                 cache_dir: str, model_id: str = "", hacks=None):
        import numpy as np
        import onnxruntime as ort

        self.np = np
        self.config = config
        self.model_id = model_id or model_dir
        self.hacks = hacks
        model_path = find_onnx_file(
            model_dir, config.precision, gpu_available(config)
        )
        if model_path is None:
            raise RuntimeError(f"no .onnx file in {model_dir}")
        tokenizer_path = os.path.join(model_dir, "tokenizer.json")
        if hacks is not None and os.path.isfile(tokenizer_path):
            try:
                hacks.prefetch_path(tokenizer_path)
            except Exception:  # noqa: BLE001 - prefetch is best-effort
                pass
        self.session, self.providers, self.weight_source = create_session(
            ort, model_path, config, cache_dir, hacks=hacks, label="rerank"
        )
        self.tokenizer = load_tokenizer(tokenizer_path)
        self.input_names = [i.name for i in self.session.get_inputs()]

    def close(self) -> None:
        """Release the ORT session deterministically (Windows file
        handles; see OnnxEngine.close). Idempotent."""
        self.session = None
        self.tokenizer = None
        gc.collect()

    def score(self, query: str, documents: list[str]) -> list[float]:
        np = self.np
        max_len = self.config.embedding_max_length or 512
        scores: list[float] = []
        for document in documents:
            encoding = self.tokenizer.encode(query, document)
            ids = encoding.ids[:max_len]
            type_ids = (encoding.type_ids or [0] * len(ids))[:max_len]
            feeds = {}
            for name in self.input_names:
                if name == "input_ids":
                    feeds[name] = np.asarray([ids], dtype=np.int64)
                elif name == "attention_mask":
                    feeds[name] = np.ones((1, len(ids)), dtype=np.int64)
                elif name == "token_type_ids":
                    feeds[name] = np.asarray([type_ids], dtype=np.int64)
                else:
                    raise RuntimeError(f"unsupported rerank model input {name!r}")
            logits = np.asarray(self.session.run(None, feeds)[0], dtype=np.float64)
            flat = logits.reshape(-1)
            if flat.size >= 2:
                # Two-class head: P(relevant) from the positive logit.
                value = float(flat[1] - flat[0])
            else:
                value = float(flat[0])
            scores.append(1.0 / (1.0 + math.exp(-value)))
        return scores


# --------------------------------------------------------------------------
# Server state + HTTP handler
# --------------------------------------------------------------------------

class State:
    def __init__(self, model_id: str, embedding_id: str | None = None,
                 config: RuntimeConfig | None = None, cfg_hash: str = "",
                 cache_dir: str | None = None, hacks=None):
        self.model_id = model_id
        self.embedding_id = embedding_id
        self.config = config or RuntimeConfig()
        self.config_hash = cfg_hash
        self.engine: OnnxEngine | None = None
        self.draft: OnnxEngine | None = None
        self.draft_id = self.config.draft_model
        self.draft_error: str | None = None
        self.error: str | None = None
        self.embeddings: EmbeddingEngine | None = None
        self.embedding_error: str | None = None
        self.rerank: RerankEngine | None = None
        self.rerank_error: str | None = None
        self.cache_dir = cache_dir or default_cache_dir()
        # Memory hacks + shared-memory segment (set at server startup;
        # None in unit tests that construct State directly).
        self.hacks = hacks
        self.shm_segment = None
        self.shm_path: str | None = None
        self.shm_thread: threading.Thread | None = None
        self.shm_stop = threading.Event()
        self._memory_shutdown_done = False
        # Generation is serialized: one KV cache, one request at a time.
        self.gen_lock = threading.Lock()
        # Live generation diagnostics, surfaced in /healthz so a client
        # staring at a silent stream can tell prefill from decode from
        # a wedged process. None when idle.
        self.generation: dict | None = None
        self.generation_lock = threading.Lock()

    # -- live generation diagnostics (surfaced in /healthz) -------------------------------------------------
    def begin_generation(self, prompt_tokens: int, stream: bool) -> None:
        with self.generation_lock:
            self.generation = {
                "phase": "prefill",
                "prompt_tokens": prompt_tokens,
                "generated_tokens": 0,
                "in_think": False,
                "stream": stream,
                "started_monotonic": time.monotonic(),
            }

    def update_generation(self, **fields) -> None:
        with self.generation_lock:
            if self.generation is not None:
                self.generation.update(fields)

    def end_generation(self) -> None:
        with self.generation_lock:
            self.generation = None

    def generation_snapshot(self) -> dict | None:
        with self.generation_lock:
            if self.generation is None:
                return None
            snap = dict(self.generation)
        snap["elapsed_s"] = round(
            time.monotonic() - snap.pop("started_monotonic"), 1
        )
        return snap

    def shutdown_memory(self) -> None:
        """Persist the prefix cache and release the memory hacks.
        Idempotent: /admin/shutdown and atexit both call it."""
        if self._memory_shutdown_done:
            return
        self._memory_shutdown_done = True
        self.shm_stop.set()
        # Join the shm serve thread before hacks.shutdown() closes the
        # segment under it; on Windows the still-open mmap/file handles
        # also block deletion of the segment file (WinError 32).
        if self.shm_thread is not None:
            self.shm_thread.join(timeout=5.0)
            self.shm_thread = None
        if self.engine is not None:
            self.engine.prefix_cache.persist(force=True)
        for engine in (self.engine, self.draft, self.embeddings, self.rerank):
            if engine is not None:
                try:
                    engine.close()
                except Exception:  # noqa: BLE001 - shutdown is best-effort
                    pass
        if self.hacks is not None:
            try:
                self.hacks.shutdown()
            except Exception as exc:  # noqa: BLE001
                log(f"memory hacks shutdown failed ({exc})")

    @property
    def status(self) -> str:
        if self.engine is not None:
            return "ok"
        if self.error:
            return "failed"
        return "loading"


STATE: State | None = None


def load_model(state: State, model: str, cache_dir: str) -> None:
    try:
        model_dir = resolve_model_dir(model, cache_dir, state.config)
        state.engine = OnnxEngine(
            model_dir, state.config, cache_dir, model,
            hacks=state.hacks, config_hash=state.config_hash,
            persist_prefix_cache=True, label="chat",
        )
        log(f"model ready: {model}")
    except Exception as exc:  # noqa: BLE001 - reported via /healthz
        state.error = str(exc)
        log(f"model failed to load: {exc}")


def load_draft(state: State, cache_dir: str) -> None:
    if not state.config.draft_model:
        return
    try:
        draft_dir = resolve_model_dir(
            state.config.draft_model, cache_dir, state.config
        )
        state.draft = OnnxEngine(
            draft_dir, state.config, cache_dir, state.config.draft_model,
            hacks=state.hacks, label="draft",
        )
        log(f"draft model ready: {state.config.draft_model} (speculative decoding on)")
    except Exception as exc:  # noqa: BLE001 - speculation is optional
        state.draft_error = str(exc)
        log(f"draft model failed to load (speculation off): {exc}")


def load_embeddings(state: State, model: str, cache_dir: str) -> None:
    try:
        model_dir = resolve_model_dir(model, cache_dir, state.config)
        state.embeddings = EmbeddingEngine(
            model_dir, state.config, cache_dir, model, hacks=state.hacks
        )
        log(f"embedding model ready: {model}")
    except Exception as exc:  # noqa: BLE001 - chat keeps working
        state.embedding_error = str(exc)
        log(f"embedding model failed to load: {exc}")


def load_rerank(state: State, cache_dir: str) -> None:
    if not state.config.rerank_model:
        return
    try:
        model_dir = resolve_model_dir(
            state.config.rerank_model, cache_dir, state.config
        )
        state.rerank = RerankEngine(
            model_dir, state.config, cache_dir, state.config.rerank_model,
            hacks=state.hacks,
        )
        log(f"rerank model ready: {state.config.rerank_model}")
    except Exception as exc:  # noqa: BLE001 - rerank is optional
        state.rerank_error = str(exc)
        log(f"rerank model failed to load: {exc}")


class IncrementalDecoder:
    """Suffix-window decoding: decode only the last few tokens and diff, so
    streaming stays O(n) instead of re-decoding the whole reply per token.
    Holds back a trailing replacement char (split multi-byte sequence)."""

    def __init__(self, engine):
        self.engine = engine
        self.ids: list[int] = []
        self.emitted = ""
        self._window_text = ""
        self._window_start = 0

    def push(self, token: int) -> str:
        self.ids.append(token)
        start = max(0, len(self.ids) - 8)
        text = self.engine.decode(self.ids[start:])
        if start == self._window_start and text.startswith(self._window_text):
            delta = text[len(self._window_text):]
        else:
            # Window moved or decode revised earlier text: fall back to a
            # full decode diff against what was already emitted.
            full = self.engine.decode(self.ids)
            delta = full[len(self.emitted):] if full.startswith(self.emitted) else ""
            text = self.engine.decode(self.ids[start:])
        self._window_start = start
        self._window_text = text
        if delta.endswith("\ufffd"):
            delta = delta[:-1]
            self._window_text = text[:-1] if text.endswith("\ufffd") else text
        self.emitted += delta
        return delta

    def finish(self) -> str:
        full = self.engine.decode(self.ids)
        delta = full[len(self.emitted):] if full.startswith(self.emitted) else ""
        self.emitted = full
        return delta


def _error_payload(message: str) -> dict:
    return {"error": {"message": message, "type": "server_error"}}


def embeddings_payload(state: State, req: dict):
    """POST /v1/embeddings logic, shared by HTTP and the shared-memory
    segment. Returns (status, payload)."""
    if not state.embedding_id:
        return 503, _error_payload(
            "no embedding model configured; start the server with "
            "--embedding-model (termed does this automatically)"
        )
    if state.embeddings is None:
        return 503, _error_payload(
            state.embedding_error
            or "embedding model is still loading; retry shortly"
        )
    raw = req.get("input")
    if isinstance(raw, str):
        texts = [raw]
    elif isinstance(raw, list) and raw and all(
        isinstance(t, str) for t in raw
    ):
        texts = raw
    else:
        return 400, _error_payload("input must be a string or array of strings")
    kind = req.get("input_type") or req.get("kind") or "passage"
    if kind not in ("query", "passage"):
        return 400, _error_payload("input_type must be 'query' or 'passage'")
    dimensions = req.get("dimensions") or 0
    try:
        dimensions = int(dimensions)
    except (TypeError, ValueError):
        return 400, _error_payload("dimensions must be an integer")
    encoding = req.get("encoding_format") or "float"
    if encoding not in ("float", "base64", "int8", "binary"):
        return 400, _error_payload(
            "encoding_format must be float, base64, int8 or binary"
        )
    try:
        matrix = state.embeddings.embed(texts, kind=kind, dimensions=dimensions)
    except Exception as exc:  # noqa: BLE001
        return 500, _error_payload(f"embedding failed: {exc}")
    data = []
    for index, vector in enumerate(matrix):
        if encoding == "float":
            value = [float(v) for v in vector]
        elif encoding == "base64":
            value = base64.b64encode(
                vector.astype("<f4").tobytes()
            ).decode("ascii")
        elif encoding == "int8":
            quantized = (vector * 127.0).round().clip(-127, 127).astype("int8")
            value = base64.b64encode(quantized.tobytes()).decode("ascii")
        else:  # binary: sign bits, 32x smaller than float32
            packed = state.embeddings.np.packbits(vector > 0)
            value = base64.b64encode(packed.tobytes()).decode("ascii")
        data.append({
            "object": "embedding", "index": index, "embedding": value,
        })
    return 200, {
        "object": "list",
        "model": state.embedding_id,
        "data": data,
        "usage": {"prompt_tokens": 0, "total_tokens": 0},
    }


def rerank_payload(state: State, req: dict):
    """POST /v1/rerank logic, shared by HTTP and shared memory.
    Returns (status, payload)."""
    if not state.config.rerank_model:
        return 503, _error_payload(
            "no rerank model configured; set agent.onnx.rerank_model"
        )
    if state.rerank is None:
        return 503, _error_payload(
            state.rerank_error or "rerank model is still loading"
        )
    query = req.get("query")
    documents = req.get("documents")
    if not isinstance(query, str) or not isinstance(documents, list) or not all(
        isinstance(d, str) for d in documents
    ):
        return 400, _error_payload(
            "query (string) and documents (string array) required"
        )
    try:
        scores = state.rerank.score(query, documents)
    except Exception as exc:  # noqa: BLE001
        return 500, _error_payload(f"rerank failed: {exc}")
    ranked = sorted(
        ({"index": i, "relevance_score": s} for i, s in enumerate(scores)),
        key=lambda item: -item["relevance_score"],
    )
    top_n = req.get("top_n")
    if isinstance(top_n, int) and top_n > 0:
        ranked = ranked[:top_n]
    return 200, {
        "model": state.config.rerank_model,
        "results": ranked,
    }


# Shared-memory request kinds (see memory_hacks.ShmSegment).
SHM_KIND_EMBEDDINGS = 1
SHM_KIND_RERANK = 2


def shm_dispatch(state: State, kind: int, payload: dict) -> dict:
    """Serve one shared-memory request through the same code path as the
    HTTP endpoints. Raises on error; the segment turns that into an
    {"error": ...} response. Chat streaming stays HTTP-only."""
    if not isinstance(payload, dict):
        raise ValueError("shared-memory payload must be an object")
    if kind == SHM_KIND_EMBEDDINGS:
        status, body = embeddings_payload(state, payload)
    elif kind == SHM_KIND_RERANK:
        status, body = rerank_payload(state, payload)
    else:
        raise ValueError(f"unknown shared-memory request kind {kind}")
    if status != 200:
        raise RuntimeError(body["error"]["message"])
    return body


def start_shm_server(state: State) -> bool:
    """Publish a shared-memory segment for embeddings/rerank when the
    hack is requested. The segment path is reported in /healthz."""
    if state.hacks is None:
        return False
    if _explicitly_off(state.config.memory, "shared_memory_ipc"):
        return False
    try:
        requested = state.hacks.status_dict().get("shared_memory_ipc", {})
        if isinstance(requested, dict) and not requested.get("requested", True):
            return False
    except Exception:  # noqa: BLE001 - status is advisory here
        pass
    try:
        # Prefer the hacks-owned constructor: it tracks the segment for
        # shutdown (close + unlink) and marks the hack effective.
        create = getattr(state.hacks, "create_shm_segment", None)
        segment = create() if create is not None else ShmSegment.create(
            state.cache_dir
        )
    except Exception as exc:  # noqa: BLE001 - HTTP keeps working
        log(f"shared-memory segment unavailable ({exc}); HTTP only")
        return False
    if segment is None:
        return False
    state.shm_segment = segment
    state.shm_path = segment.path

    def serve() -> None:
        while not state.shm_stop.is_set():
            try:
                segment.serve_once(
                    lambda kind, payload: shm_dispatch(state, kind, payload),
                    timeout_s=1.0,
                )
            except Exception as exc:  # noqa: BLE001
                if not state.shm_stop.is_set():
                    log(f"shared-memory serve error ({exc})")
                    time.sleep(0.1)

    state.shm_thread = threading.Thread(
        target=serve, daemon=True, name="shm-server")
    state.shm_thread.start()
    log(f"shared-memory segment ready: {state.shm_path}")
    return True


class Handler(BaseHTTPRequestHandler):
    protocol_version = "HTTP/1.1"

    def log_message(self, fmt, *args):  # noqa: A002 - stdlib signature
        log(fmt % args)

    # -- helpers ------------------------------------------------------------
    def _send_json(self, status: int, payload: dict) -> None:
        body = json.dumps(payload).encode("utf-8")
        self.send_response(status)
        self.send_header("Content-Type", "application/json")
        self.send_header("Content-Length", str(len(body)))
        try:
            self.end_headers()
            self.wfile.write(body)
            self.wfile.flush()
        except (BrokenPipeError, ConnectionResetError,
                ConnectionAbortedError):
            # A client that already went away (e.g. a health probe
            # that timed out while generation held the GIL) must not
            # turn a completed server-side response into a traceback.
            # ConnectionAbortedError is WinError 10053 on Windows and
            # a sibling of the other two, not a subclass.
            log("client disconnected before a JSON response completed")
            self.close_connection = True

    def _error(self, status: int, message: str) -> None:
        self._send_json(status, {"error": {"message": message, "type": "server_error"}})

    def _read_json(self) -> dict | None:
        length = int(self.headers.get("Content-Length") or 0)
        if length <= 0 or length > MAX_BODY_BYTES:
            self._error(400, "request body missing or too large")
            return None
        try:
            data = json.loads(self.rfile.read(length).decode("utf-8"))
        except (ValueError, UnicodeDecodeError):
            self._error(400, "request body is not valid JSON")
            return None
        if not isinstance(data, dict):
            self._error(400, "request body must be a JSON object")
            return None
        return data

    # -- routes -------------------------------------------------------------
    @property
    def route(self) -> str:
        return self.path.split("?", 1)[0].rstrip("/") or "/"

    def do_GET(self):  # noqa: N802 - stdlib name
        state = STATE
        assert state is not None
        if self.route in ("/healthz", "/health", "/v1/healthz"):
            payload = {
                "status": state.status,
                "version": __version__,
                "model": state.model_id,
                "embedding_model": state.embedding_id,
                "config_hash": state.config_hash,
                "generation": state.generation_snapshot(),
                "memory_hacks": (
                    state.hacks.status_dict() if state.hacks is not None else {}
                ),
                "shm_segment": state.shm_path,
            }
            if state.error:
                payload["error"] = state.error
            if state.embedding_id:
                payload["embeddings"] = (
                    "ok" if state.embeddings is not None
                    else "failed" if state.embedding_error else "loading"
                )
                if state.embedding_error:
                    payload["embedding_error"] = state.embedding_error
            if state.engine is not None:
                payload["runtime"] = state.engine.runtime_info()
            if state.embeddings is not None:
                payload["embedding_runtime"] = state.embeddings.runtime_info()
            if state.config.draft_model:
                payload["draft_model"] = state.config.draft_model
                payload["speculative"] = (
                    "ok" if state.draft is not None
                    else "failed" if state.draft_error else "loading"
                )
            if state.config.rerank_model:
                payload["rerank_model"] = state.config.rerank_model
                payload["rerank"] = (
                    "ok" if state.rerank is not None
                    else "failed" if state.rerank_error else "loading"
                )
            self._send_json(200 if state.status == "ok" else 503, payload)
        elif self.route in ("/v1/models", "/models"):
            data = [{"id": state.model_id, "object": "model", "owned_by": "termed"}]
            if state.embedding_id:
                data.append({
                    "id": state.embedding_id, "object": "model",
                    "owned_by": "termed",
                })
            self._send_json(200, {"object": "list", "data": data})
        else:
            self._error(404, f"unknown path {self.route}")

    def do_POST(self):  # noqa: N802 - stdlib name
        state = STATE
        assert state is not None
        if self.route in ("/admin/shutdown", "/v1/admin/shutdown"):
            self._send_json(200, {"status": "shutting_down"})
            state.shutdown_memory()
            threading.Thread(target=self.server.shutdown, daemon=True).start()
            return
        if self.route in ("/v1/chat/completions", "/chat/completions"):
            self._chat(state)
        elif self.route in ("/v1/embeddings", "/embeddings"):
            self._embeddings(state)
        elif self.route in ("/v1/rerank", "/rerank"):
            self._rerank(state)
        else:
            self._error(404, f"unknown path {self.route}")

    # -- chat ---------------------------------------------------------------
    def _generate_text(self, state: State, prompt_ids: list[int],
                       max_tokens: int, sampling: Sampling,
                       extra_stops: list[str], on_token=None):
        """Generate, strip think blocks, stop at hallucinated turns/tool
        calls. Returns (text, finish_reason, generated_token_count)."""
        engine = state.engine
        assert engine is not None
        stops = list(DEFAULT_STOP_STRINGS) + [s for s in extra_stops if s]
        decoder = IncrementalDecoder(engine)
        text = ""
        emitted = 0
        finish = "length"
        count = 0
        think_open = False
        started = time.monotonic()
        first_token_at = None
        state.begin_generation(len(prompt_ids), on_token is not None)
        log(
            f"chat generation started: prompt_tokens={len(prompt_ids)} "
            f"max_tokens={max_tokens} stream={on_token is not None}"
        )
        for token in engine.generate_tokens(
            prompt_ids, max_tokens, sampling, draft=state.draft
        ):
            count += 1
            if first_token_at is None:
                first_token_at = time.monotonic()
                log(
                    f"first token after {first_token_at - started:.1f}s "
                    f"(prefill complete, prompt_tokens={len(prompt_ids)})"
                )
            delta = decoder.push(token)
            text += delta
            was_think = think_open
            if "<think>" in text and "</think>" not in text:
                think_open = True
            if think_open and "</think>" in text:
                text = text.split("</think>", 1)[1].lstrip("\n")
                think_open = False
                emitted = 0
            if think_open and not was_think:
                log("model entered <think> block (output withheld until it closes)")
            elif was_think and not think_open:
                log("model left <think> block")
            state.update_generation(
                phase="decode", generated_tokens=count, in_think=think_open
            )
            elapsed = time.monotonic() - started
            if count % 256 == 0 and elapsed > 15:
                log(
                    f"generation progress: {count} tokens in {elapsed:.0f}s "
                    f"(~{count / elapsed:.1f} tok/s), prompt_tokens={len(prompt_ids)}"
                )
            if think_open:
                continue
            cut = None
            for stop in stops:
                index = text.find(stop)
                if index != -1 and (cut is None or index < cut):
                    cut = index
            tool_end = text.find("</tool_call>")
            if tool_end != -1:
                end = tool_end + len("</tool_call>")
                if cut is None or end <= cut:
                    text = text[:end]
                    finish = "stop"
                    if on_token and len(text) > emitted:
                        on_token(text[emitted:])
                    break
            if cut is not None:
                text = text[:cut]
                finish = "stop"
                if on_token and len(text) > emitted:
                    on_token(text[emitted:])
                break
            # Hold back a tail that could still grow into a stop string.
            safe = len(text)
            for stop in stops:
                for keep in range(1, min(len(stop), len(text)) + 1):
                    if text.endswith(stop[:keep]):
                        safe = min(safe, len(text) - keep)
            if on_token and safe > emitted:
                on_token(text[emitted:safe])
                emitted = safe
            if token in getattr(engine, "eos_ids", set()):
                finish = "stop"
                break
        elapsed = time.monotonic() - started
        rate = count / elapsed if elapsed > 0 else 0.0
        log(
            f"chat generation finished: {count} tokens in {elapsed:.1f}s "
            f"({rate:.1f} tok/s), finish={finish}"
        )
        if finish == "length" and not think_open:
            tail = decoder.finish()
            if tail:
                text += tail
        if think_open:
            text = ""
        if on_token and finish == "length" and len(text) > emitted:
            on_token(text[emitted:])
        return text, finish, count

    def _chat(self, state: State) -> None:
        req = self._read_json()
        if req is None:
            return
        if state.engine is None:
            self._error(
                503,
                state.error
                or "local model is still loading; retry shortly",
            )
            return
        messages = req.get("messages")
        if not isinstance(messages, list) or not messages:
            self._error(400, "messages must be a non-empty array")
            return
        max_tokens = req.get("max_tokens") or req.get("max_completion_tokens") or 1024
        try:
            max_tokens = max(1, min(int(max_tokens), MAX_OUTPUT_TOKENS))
        except (TypeError, ValueError):
            self._error(400, "max_tokens must be an integer")
            return
        sampling = Sampling.from_request(state.config, req)
        stop = req.get("stop") or []
        if isinstance(stop, str):
            stop = [stop]
        prompt = render_chat(messages, state.engine.chat_template)
        prompt_ids = state.engine.encode(prompt)
        stream = bool(req.get("stream"))
        include_usage = bool(
            (req.get("stream_options") or {}).get("include_usage")
        )
        with state.gen_lock:
            if stream:
                self._chat_stream(
                    state, prompt_ids, max_tokens, sampling, stop, include_usage
                )
            else:
                try:
                    text, finish, count = self._generate_text(
                        state, prompt_ids, max_tokens, sampling, stop
                    )
                except Exception as exc:  # noqa: BLE001
                    self._error(500, f"generation failed: {exc}")
                    return
                finally:
                    state.end_generation()
                self._send_json(200, {
                    "id": "chatcmpl-local",
                    "object": "chat.completion",
                    "model": state.model_id,
                    "choices": [{
                        "index": 0,
                        "message": {"role": "assistant", "content": text},
                        "finish_reason": finish,
                    }],
                    "usage": {
                        "prompt_tokens": len(prompt_ids),
                        "completion_tokens": count,
                        "total_tokens": len(prompt_ids) + count,
                    },
                })

    def _chat_stream(self, state, prompt_ids, max_tokens, sampling, stop,
                     include_usage) -> None:
        self.send_response(200)
        self.send_header("Content-Type", "text/event-stream")
        self.send_header("Cache-Control", "no-cache")
        self.end_headers()

        # Serialize writes: the keepalive thread and the generation
        # loop both write to wfile, and interleaved partial chunks
        # would corrupt the SSE framing.
        send_lock = threading.Lock()
        last_send = [time.monotonic()]

        def send_text(text: str) -> None:
            try:
                with send_lock:
                    self.wfile.write(text.encode())
                    self.wfile.flush()
                    last_send[0] = time.monotonic()
            except (BrokenPipeError, ConnectionResetError,
                    ConnectionAbortedError) as exc:
                # ConnectionAbortedError is what a vanished client
                # looks like on Windows (WinError 10053); it is a
                # sibling of the other two, not a subclass, so it
                # must be named explicitly.
                raise ClientGone from exc

        def send(payload: dict) -> None:
            send_text(f"data: {json.dumps(payload)}\n\n")

        send_done = threading.Event()

        def keepalive() -> None:
            # Prefill and <think> blocks can stay silent for minutes
            # on CPU while the model is perfectly alive; SSE comments
            # keep the client's per-read stall timeout from aborting
            # a healthy generation. Clients skip ':' lines.
            while not send_done.wait(SSE_KEEPALIVE_SECONDS):
                if time.monotonic() - last_send[0] < SSE_KEEPALIVE_SECONDS:
                    continue
                try:
                    with send_lock:
                        # Re-check under the lock: send_done is set
                        # just before the final [DONE] write, and a
                        # comment landing after it would corrupt the
                        # next response on a keep-alive connection.
                        if send_done.is_set():
                            return
                        self.wfile.write(b": keepalive\n\n")
                        self.wfile.flush()
                        last_send[0] = time.monotonic()
                except (OSError, ValueError):
                    return

        threading.Thread(
            target=keepalive, daemon=True, name="sse-keepalive"
        ).start()

        def chunk(delta: dict, finish=None) -> dict:
            return {
                "id": "chatcmpl-local",
                "object": "chat.completion.chunk",
                "model": state.model_id,
                "choices": [{
                    "index": 0, "delta": delta, "finish_reason": finish,
                }],
            }

        try:
            send(chunk({"role": "assistant"}))
            text, finish, count = self._generate_text(
                state, prompt_ids, max_tokens, sampling, stop,
                on_token=lambda piece: send(chunk({"content": piece})),
            )
            send(chunk({}, finish=finish))
            if True:  # usage always reported; clients may ignore it
                send({
                    "id": "chatcmpl-local",
                    "object": "chat.completion.chunk",
                    "model": state.model_id,
                    "choices": [],
                    "usage": {
                        "prompt_tokens": len(prompt_ids),
                        "completion_tokens": count,
                        "total_tokens": len(prompt_ids) + count,
                    },
                })
            send_done.set()
            send_text("data: [DONE]\n\n")
        except ClientGone:
            log("client disconnected mid-stream; generation stopped")
        except Exception as exc:  # noqa: BLE001
            log(f"streaming generation failed: {exc}")
            send_done.set()
            # Terminate the stream NOW with an SSE error + [DONE]. The
            # response has no Content-Length (chunked SSE on a keep-alive
            # connection), so just returning leaves the client waiting
            # until its stall timeout (observed: 150s hang after an
            # Expand shape failure during generation).
            try:
                send({"error": {
                    "message": f"generation failed: {exc}",
                    "type": "server_error",
                }})
                send_text("data: [DONE]\n\n")
            except (BrokenPipeError, ConnectionResetError,
                    ConnectionAbortedError, ClientGone):
                pass
            self.close_connection = True
        finally:
            send_done.set()
            state.end_generation()

    # -- embeddings / rerank (shared with shared memory) -------------------
    def _embeddings(self, state: State) -> None:
        req = self._read_json()
        if req is None:
            return
        status, payload = embeddings_payload(state, req)
        self._send_json(status, payload)

    def _rerank(self, state: State) -> None:
        req = self._read_json()
        if req is None:
            return
        status, payload = rerank_payload(state, req)
        self._send_json(status, payload)


def main(argv: list[str] | None = None) -> int:
    parser = argparse.ArgumentParser(description="termed local ONNX inference server")
    parser.add_argument("--model", default=DEFAULT_MODEL)
    parser.add_argument("--embedding-model", default=DEFAULT_EMBEDDING_MODEL)
    parser.add_argument("--config-json", default="")
    parser.add_argument("--host", default="127.0.0.1")
    parser.add_argument("--port", type=int, default=8080)
    parser.add_argument("--cache-dir", default=default_cache_dir())
    parser.add_argument("--prewarm", action="store_true",
                        help="download the chat model and exit")
    parser.add_argument("--prewarm-embeddings", action="store_true",
                        help="download the embedding model and exit")
    args = parser.parse_args(argv)
    try:
        config = RuntimeConfig.from_json(args.config_json)
    except RuntimeError as exc:
        print(str(exc), file=sys.stderr)
        return 2
    if args.prewarm or args.prewarm_embeddings:
        try:
            if args.prewarm:
                print(prewarm(args.model, args.cache_dir, config))
            if args.prewarm_embeddings and args.embedding_model:
                print(prewarm(args.embedding_model, args.cache_dir, config))
            if config.draft_model:
                print(prewarm(config.draft_model, args.cache_dir, config))
            if config.rerank_model:
                print(prewarm(config.rerank_model, args.cache_dir, config))
        except Exception as exc:  # noqa: BLE001
            print(f"prewarm failed: {exc}", file=sys.stderr)
            return 1
        return 0

    # Memory hacks first: process-level hacks (priority, affinity, timer
    # resolution, ...) must land before any session loads. The cache dir
    # is the same family the optimized-graph cache uses.
    hacks = MemoryHacks(
        config.memory if isinstance(config.memory, dict) else None,
        cache_dir=args.cache_dir,
    )
    try:
        hacks.apply_process_hacks()
    except Exception as exc:  # noqa: BLE001 - hacks never block startup
        log(f"apply_process_hacks failed ({exc}); continuing")

    global STATE
    STATE = State(
        args.model,
        args.embedding_model or None,
        config,
        config_hash(args.config_json),
        cache_dir=args.cache_dir,
        hacks=hacks,
    )
    atexit.register(STATE.shutdown_memory)
    start_shm_server(STATE)
    server = ThreadingHTTPServer((args.host, args.port), Handler)
    # Bound port on stdout (matters when --port 0 picks a free one);
    # termed redirects stdout to its log file, so this is harmless there.
    print(server.server_address[1], flush=True)
    log(f"listening on http://{args.host}:{server.server_address[1]} "
        f"model={args.model} embedding={args.embedding_model}")
    threading.Thread(
        target=load_model, args=(STATE, args.model, args.cache_dir), daemon=True
    ).start()
    if args.embedding_model:
        threading.Thread(
            target=load_embeddings,
            args=(STATE, args.embedding_model, args.cache_dir),
            daemon=True,
        ).start()
    threading.Thread(
        target=load_draft, args=(STATE, args.cache_dir), daemon=True
    ).start()
    threading.Thread(
        target=load_rerank, args=(STATE, args.cache_dir), daemon=True
    ).start()
    try:
        server.serve_forever()
    except KeyboardInterrupt:
        pass
    STATE.shutdown_memory()
    return 0


if __name__ == "__main__":
    raise SystemExit(main())
