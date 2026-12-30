# Local ONNX inference for termed

`onnx_server.py` serves an OpenAI-compatible `/v1` API from local ONNX
models using [ONNX Runtime](https://onnxruntime.ai): chat completions,
document embeddings, and optional cross-encoder reranking. It is termed's
default provider — termed starts it automatically, downloads the models on
first use, and passes its `agent.onnx` runtime configuration as
`--config-json`. Normal termed use needs no manual Python server and no
manual package install: if the selected Python lacks the requirements,
termed prepares `~/.config/termed/python-env/` itself (disable with
`TERMED_NO_MANAGED_PYTHON=1`). The manual commands below are only for
standalone development/debugging.

## Setup (standalone/development only)

```sh
pip install -r local_inference/requirements.txt
# GPU: onnxruntime-gpu (CUDA) or onnxruntime-directml (Windows DirectML)
# instead of the plain onnxruntime wheel.
```

## Run by hand (standalone/development only)

```sh
python3 local_inference/onnx_server.py
# defaults: chat onnx-community/Qwen2.5-Coder-0.5B-Instruct,
# embeddings Xenova/bge-small-en-v1.5, http://127.0.0.1:8080/v1
python3 local_inference/onnx_server.py --model /path/to/model-dir --port 8080
python3 local_inference/onnx_server.py --prewarm --prewarm-embeddings
```

Runtime operation (execution-provider chain with fallback, threading,
graph optimization + caches, precision/variant policy, chunked prefill,
prefix KV cache, speculative decoding, sampling, embedding
pooling/prefixes) is configured through `--config-json`; see
[docs/local-inference.md](../docs/local-inference.md) for the full
reference. `GET /healthz` reports the effective runtime.

## Choosing a model

Any Hugging Face repo with ONNX weights + `tokenizer.json` works. Set the
**Model** field to the repo id (or a local directory path) to use it.

## Tests

```sh
pip install -r local_inference/requirements-dev.txt   # adds `onnx`
python3 -m unittest discover -s local_inference/tests -v
```
