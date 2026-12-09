# GigaAM v4 golden recordings

Six public Russian recordings, read by human speakers, from the FLEURS `ru_ru` development split. The seven fixtures cover mono audio, MP4, a silent left or right channel and two simultaneous channels. Audio was resampled and encoded as Opus or AAC. The MP4 has a black video track. The stereo examples were made by routing or mixing the source readings. Original source filenames, human transcripts and the exact dataset revision are in `golden.json`.

Source and attribution — Alexis Conneau et al., [FLEURS: Few-shot Learning Evaluation of Universal Representations of Speech](https://arxiv.org/abs/2205.12446), [pinned FLEURS dataset](https://huggingface.co/datasets/google/fleurs/tree/70bb2e84b976b7e960aa89f1c648e09c59f894dd/data/ru_ru), [CC BY 4.0](https://creativecommons.org/licenses/by/4.0/).

The baseline came from the archived Python GigaAM v4 runtime, using ONNX Runtime 1.23.2, the same FFmpeg inputs and the same pinned model files. WER compares both implementations to the human transcripts after lowercasing, replacing ё with е and removing punctuation. The test allows one extra word error across the suite and 120 ms of endpoint drift. These fixtures measure regression on short read speech. They do not measure performance on real meetings.
