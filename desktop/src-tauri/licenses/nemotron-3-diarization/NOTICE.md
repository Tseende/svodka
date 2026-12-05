# Nemotron-3-Diarization

OpenSpeek uses `nvidia/Nemotron-3-Diarization` for local speaker diarization.

- Model: https://huggingface.co/nvidia/Nemotron-3-Diarization
- Pinned revision: `52a432672732425e4c19765b9fec9b5810e6f4ba`
- File: `Nemotron-3-Diarization.q8_0.gguf`
- SHA-256: `08456d9e22cd9a323c0364d98375f3746d6e68507ebb705cd46438c534c7a3a1`
- Runtime: NVIDIA NeMo-Speech.cpp `v0.3.1`
- License: OpenMDW-1.1 (see `LICENSE` in this directory)

The model weights are downloaded on first use and cached locally. The
NeMo-Speech.cpp runtime archive is bundled by `desktop/scripts/prepare-runtime.cjs`
and includes its own license and third-party notices under
`nemo-speech/share/licenses/nemo-speech/`.
