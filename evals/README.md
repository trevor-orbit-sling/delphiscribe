# Dictation evals

Build DelphiScribe and install a Standard model under **Settings → Models**. Install Qwen3-ASR 0.6B for the Taiwan preset, or use Cohere to test its fallback. The starter clips use `espeak-ng` and `sox`. They check language routing, writing system, order numbers, deadlines, and workplace acronyms.

```sh
./scripts/eval-dictation --cpu
./scripts/eval-dictation --case taiwan-traditional --json
```

Build a second manifest with recordings of people using the app. Each case has an `id`, `language`, `reference`, and an `audio` path to a 16 kHz mono PCM16 WAV, relative to the manifest. Choose `wer` for Spanish, French, and English or `cer` for Mandarin. Set the `max_error` fraction and optionally list exact terms in `must_include` or `must_not_include`. Keep accent marks and Traditional Chinese characters in the reference. Omitting `audio` lets the runner synthesize a clip from its `voice` and text.

WER and CER ignore case and punctuation while retaining accent marks and writing system. The `must_include` and `must_not_include` checks look for a phrase anywhere in the transcript, ignoring case but preserving punctuation and spelling. The report includes decode and total CLI time in milliseconds and returns a nonzero exit code for a failed check. Set `max_total_ms` if you have a timing budget for the test machine. Total CLI time includes model startup. To compare models, pass the candidate through `DELPHISCRIBE_ASR` and run the same manifest on the same machine. Keep the transcripts and reports local when using real recordings.

| Scenario | Measure or check |
| --- | --- |
| Messages, email, numbers, and names | WER or CER and exact checks for dates, punctuation, amounts, names, acronyms, and email addresses. Compare Literal and Clean separately. |
| Taiwanese Mandarin mixed with English | Use local speakers and include product names and workplace terms. Check CER, Traditional characters, and preservation of English terms. |
| Noise and uneven pacing | Use quiet speech, a distant microphone, room noise, long pauses, and a late correction. Check omissions, false inserts, and repeated phrases. |
| Live English | Compare the first visible word and the final flush from input timestamps. Check that earlier words stay in place as more words arrive. Batch decode time is a different measurement. |
| Caret context and spacing | Dictate twice into a draft, then move the caret into an existing sentence and dictate again. Check spaces and punctuation at each insertion boundary. Repeat in a field that exposes no surrounding text. |
| Focus and clipboard | Switch targets, close a window, use a terminal, and start with an image on the clipboard. Check that text never lands in a new target and that the clipboard remains intact. |
| Start/stop and cancellation | Try a short tap, a long session, repeated toggles, and Escape. Check that the recording ends promptly and only one session owns the microphone. |
| Recording feedback | Speak quietly and loudly, then pause. Check the glow is visible outside the correct window, lets pointer events pass, and stays steady with desktop animations disabled. |
