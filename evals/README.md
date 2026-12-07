# Dictation evals

Build DelphiScribe and install Cohere Transcribe under **Settings → Models**. Install Qwen3-ASR to exercise the preferred Mandarin model. The starter clips use `espeak-ng` and `sox` to check English, Spanish, French, Mandarin in Traditional Chinese, and details such as order numbers and workplace acronyms.

```sh
./scripts/eval-dictation --cpu
./scripts/eval-dictation --case spanish-dictation --json
```

Build a second manifest with recordings of people using the app. Each case has an `id`, `language`, `reference`, and an `audio` path to a 16 kHz mono PCM16 WAV, relative to the manifest. Use `wer` for word error or `cer` for character error. Set the `max_error` fraction and optionally list exact terms in `must_include` or `must_not_include`. Keep accent marks in the reference. Omitting `audio` lets the runner synthesize a clip from its `voice` and text.

WER and CER ignore case and punctuation while retaining accent marks and writing system. The `must_include` and `must_not_include` checks look for a phrase anywhere in the transcript, ignoring case but preserving punctuation and spelling. The report includes decode and total CLI time in milliseconds and returns a nonzero exit code for a failed check. Set `max_total_ms` if you have a timing budget for the test machine. Total CLI time includes model startup. To compare models, pass the candidate through `DELPHISCRIBE_ASR` and run the same manifest on the same machine. Keep the transcripts and reports local when using real recordings.

| Scenario | Measure or check |
| --- | --- |
| Messages, email, numbers, and names | WER or CER and exact checks for dates, punctuation, amounts, names, acronyms, and email addresses. Compare Literal and Clean separately. |
| Noise and uneven pacing | Use quiet speech, a distant microphone, room noise, long pauses, and a late correction. Check omissions, false inserts, and repeated phrases. |
| Live English | Compare the first visible word and the final flush from input timestamps. Check that earlier words stay in place as more words arrive. Batch decode time is a different measurement. |
| Caret context and spacing | Dictate twice into a draft, then move the caret into an existing sentence and dictate again. Check spaces and punctuation at each insertion boundary. Repeat in a field that exposes no surrounding text. |
| Focus and clipboard | Switch targets, close a window, use a terminal, and start with an image on the clipboard. Check that text never lands in a new target and that the clipboard remains intact. |
| Start/stop and cancellation | Try a short tap, a long session, repeated toggles, and Escape. Check that the recording ends promptly and only one session owns the microphone. |
| Recording feedback | Speak quietly and loudly, then pause. Check the glow is visible outside the correct window, lets pointer events pass, and stays steady with desktop animations disabled. |

## Cleanup

Cases tagged `cleanup` use the Clean or Email style. They check filler words, spoken corrections, spoken lists, and that names, numbers, negation, questions, and instructions survive. Run them with the cleanup model chosen in **Models**, or pass another GGUF through `DELPHISCRIBE_CLEANUP`:

```sh
./scripts/eval-dictation --tag cleanup
DELPHISCRIBE_CLEANUP=/path/to/model.gguf ./scripts/eval-dictation --tag cleanup
./scripts/eval-dictation --profile clean --case english-message   # an older fixture through cleanup
```

`must_include` accepts a list of alternatives, `must_not_include_words` matches whole words, and `max_cleanup_ms: 0` checks that cleanup was skipped. To time the cleanup step alone, pipe one phrase per line into `delphiscribe cleanup-text`. It prints JSON lines with the rule-cleaned text, the model reply, and `cleanup_ms`.

Results on December 7, 2026, with Cohere Transcribe and llama.cpp b12898 on a Radeon RX 7600 XT (Vulkan):

| Cleanup | Cleanup cases passed | Older fixtures with `--profile clean` | Cleanup time per phrase |
| --- | --- | --- | --- |
| None (before this change) | 5 of 15 | 6 of 6 | 0 ms |
| Rules only (model Off) | 9 of 15 | 6 of 6 | 0 ms |
| Granite 4.0 1B Q4_K_M (default) | 15 of 15 | 6 of 6 | median 108 ms, p90 177 ms |
| Qwen3 4B Instruct 2507 Q4_K_M | 15 of 15 | 6 of 6 | median 172 ms, p90 291 ms |
| Qwen3 1.7B Q4_K_M (not shipped) | 12 of 15 | 6 of 6 | median about 100 ms |

Timings come from 36 text phrases with a median of 10.5 words. On the CPU, Granite 4.0 1B took a median of 380 ms and a p90 of 560 ms. Qwen3 1.7B missed a mid-sentence time correction, an ordinal list, and "like" as filler, so Granite 4.0 1B became the small model. Granite 3.3 2B also passed every case but is 1.55 GB.

The service rejects a model reply that adds words, changes a number or pronoun, or drops a name, number, negation, or most of the text without a spoken correction. It then keeps the rule-cleaned text. A rejected reply appears as `(fallback)` in the report.

## Voice editing

`evals/edit-requests.jsonl` holds spoken-style instructions and the text they edit. Pipe it through the hidden `edit-text` command to run the edit prompt with the same checks the service uses. It prints the rewrite or the reason it was rejected, with `edit_ms`:

```sh
delphiscribe edit-text < evals/edit-requests.jsonl
delphiscribe --cleanup-model /path/to/model.gguf edit-text < evals/edit-requests.jsonl
```

Results on December 7, 2026, with llama.cpp b12898 on a Radeon RX 7600 XT (Vulkan). Loading took 1.1 s for Qwen3 4B and 0.7 s for Granite 4.0 1B; the service loads the model while the instruction is spoken.

| Instruction | Qwen3 4B Instruct (preferred) | Granite 4.0 1B |
| --- | --- | --- |
| make this shorter | Kept the invoice number, amount and Friday. 644 ms | Kept them, dropped the greeting. 361 ms |
| make it more polite | Polite question. 319 ms | Polite question. 169 ms |
| turn this into a bulleted list | Four clean bullets. 262 ms | Nested bullets with the lead-in as an item. 265 ms |
| um fix the grammar | Fixed verbs, kept "Me and Priya". 297 ms | "Priya and I were…". 174 ms |
| translate this to French | Correct, kept 9 heures and lundi. 171 ms | Correct. 124 ms |
| make it sound more casual | Kept the date and sign-off. 331 ms | Dropped the sign-off. 228 ms |
| change Tuesday to Wednesday | Exact. 246 ms | Exact. 134 ms |
| what time is it in London (a question) | Edited "our time" to "your time" instead of answering. 214 ms | Returned the question; the service rejected it and changed nothing. 72 ms |

Every rewrite is shown in a preview before anything is replaced, so a weak rewrite costs a key press, not the original text.
