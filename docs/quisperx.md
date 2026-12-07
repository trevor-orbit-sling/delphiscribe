# QuisperX Medium

QuisperX Medium is the University of Canterbury's fine-tune of Whisper Medium on New Zealand English. DelphiScribe uses a locally converted Q8_0 GGUF in Standard mode. The publisher's weights are licensed CC BY-NC-SA 4.0. [Official weights and license](https://figshare.canterbury.ac.nz/articles/software/QuisperX_ASR_models/34988068)

If the model is already listed as installed in **Settings → Models**, select **English (New Zealand)** under **General → Language**, save, and restart dictation.

## Prepare the model file

Download `quisperx-medium.tar.gz` from the publisher and extract it into a new directory. The Medium archive has MD5 `57fc8a430a988c8b985ed67a7ee4ca67`. The extracted directory should contain `model.bin`, `tokenizer.json`, and the publisher's configuration files.

Use Python 3.12 with CPU PyTorch, NumPy, `safetensors`, `transformers`, and `gguf`. The tested conversion used PyTorch 2.7.1, `safetensors` 0.7.0, `transformers` 4.51.3, and `gguf` 0.17.1. Save `config.json` and `generation_config.json` from the pinned Whisper Medium repository into a separate metadata directory. The script takes the tokenizer and audio preprocessor from the QuisperX archive. [Whisper Medium metadata](https://huggingface.co/openai/whisper-medium/tree/abdf7c39ab9d0397620ccaea8974cc764cd0953e)

Check out transcribe.cpp v0.5.2 and build its `transcribe-quantize` target. Run these commands with the three paths set for your machine. [Transcribe.cpp v0.5.2](https://github.com/handy-computer/transcribe.cpp/tree/v0.5.2)

```sh
python scripts/convert-quisperx.py ./quisperx-medium ./whisper-metadata ./quisperx-weights
python ./transcribe.cpp/scripts/convert-whisper.py ./quisperx-weights ./quisperx-medium-F32.gguf \
  --repo-id nzilbb/quisperX --variant whisper-medium
./transcribe.cpp/build/bin/transcribe-quantize ./quisperx-medium-F32.gguf \
  ./quisperx-medium-Q8_0.gguf --quant Q8_0
```

Move `quisperx-medium-Q8_0.gguf` to the folder shown under **Settings → Models**, then choose **Check installed models**. The model runs locally after installation.
