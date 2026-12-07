# Wattle Australian English

Wattle is an experimental fine-tune of NVIDIA Parakeet TDT 0.6B v2 for Standard Australian English dictation. The training runner uses one Modal L4 in the existing PropApp workspace. The exported GGUF runs locally through DelphiScribe. [NVIDIA model card and license](https://huggingface.co/nvidia/parakeet-tdt-0.6b-v2)

## Train and measure

Download the Australian English Common Voice v24 archive through Mozilla Data Collective. Upload it to the private training volume. The preparation code splits by speaker, caps clips per speaker and excludes held-out prompts from training. The runner measures the same held-out clips before and after fine-tuning. [Dataset and use terms](https://mozilladatacollective.com/datasets/cmko7havo02f5nw07rbwwhowe)

```bash
modal volume create --profile propapp-2026 delphiscribe-wattle
modal volume put --profile propapp-2026 delphiscribe-wattle /path/to/en-au.tar.gz /input/en-au.tar.gz
modal run --profile propapp-2026 training/wattle/modal_train.py::main --run-id wattle-your-run --max-steps 120
```

Use a new run ID each time. This recipe adapts the top four encoder layers and preserves the decoder, joint network and encoder batch statistics. Add `--smoke` for a one-step run on synthetic fixtures. Scored runs write a NeMo checkpoint, WER on 400 held-out clips and a Q4_K_M GGUF under `/runs/<run-id>`.

If export fails after scoring, rerun the export on CPU using the saved checkpoint.

```bash
modal run --profile propapp-2026 training/wattle/modal_train.py::reexport --run-id wattle-your-run
```

## Test in DelphiScribe

Download the GGUF from the private volume and run it against a 16 kHz mono WAV before installing. Compare names, numbers and time to first insertion on natural dictation as well as WER on Common Voice. Keep the pinned base and model attribution with any published weights.

```bash
modal volume get --profile propapp-2026 delphiscribe-wattle /runs/wattle-your-run/wattle-en-au-Q4_K_M.gguf /tmp/wattle-en-au-Q4_K_M.gguf
delphiscribe --language australian-english --asr-model /tmp/wattle-en-au-Q4_K_M.gguf transcribe sample.wav --profile literal
```

Place a verified `wattle-en-au-Q4_K_M.gguf` in the folder shown under **Settings → Models**. Select **English (Australia)** and **Standard** in General, save, and restart dictation. Without the file, Standard Australian English uses Cohere Transcribe. Live English uses Parakeet Unified English.
