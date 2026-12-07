"""Turn the Mozilla Australian English archive into speaker-disjoint NeMo manifests."""

import csv
import hashlib
import json
import math
import re
import statistics
import tarfile
from collections import Counter
from pathlib import Path

DATASET = "Mozilla Common Voice v24 English en-AU (cmko7havo02f5nw07rbwwhowe)"


def normalise(text):
    return " ".join(re.findall(r"[^\W_]+(?:['’][^\W_]+)*", text.casefold()))


def rank(value):
    return int.from_bytes(hashlib.sha256(value.encode()).digest()[:8], "big")


def prepare(archive, root):
    with tarfile.open(archive, "r:gz") as source:
        # The CSV and regular clips are all we need. Reject archive links.
        source.extractall(
            root,
            members=(
                member
                for member in source
                if member.isfile()
                and Path(member.name).suffix.lower() in {".csv", ".mp3"}
            ),
            filter="data",
        )

    (labels,) = root.rglob("commonvoice-v24_en-AU.csv")
    clips = {path.name: path for path in root.rglob("*.mp3")}
    subsets = {"train": [], "validation": [], "test": []}
    with labels.open(encoding="utf-8-sig", newline="") as table:
        rows = list(csv.DictReader(table))
    durations = [float(row["duration_ms"]) for row in rows]
    # This Common Voice release stores seconds in the duration_ms column.
    scale = 1000 if statistics.median(durations) >= 500 else 1
    for row, measured in zip(rows, durations):
        speaker = row["client_id"].strip()
        text = row["sentence"].strip()
        path = clips.get(Path(row["path"]).name)
        duration = measured / scale
        if (
            not speaker
            or not normalise(text)
            or path is None
            or not math.isfinite(duration)
            or not 0.8 <= duration <= 15
        ):
            continue
        if int(row["up_votes"]) < 2 or int(row["down_votes"]) >= 2:
            continue
        group = rank(speaker) % 10
        subset = "test" if group == 0 else "validation" if group == 1 else "train"
        subsets[subset].append(
            (
                speaker,
                {
                    "audio_filepath": str(path),
                    "duration": duration,
                    "text": text,
                },
            )
        )

    # Exclude prompted sentences from training when they also appear on held-out speakers.
    held_out = {
        normalise(row["text"])
        for subset in ("validation", "test")
        for _, row in subsets[subset]
    }
    summary = {}
    for subset, samples in subsets.items():
        counts = Counter()
        limit = 300 if subset == "train" else 40
        rows = []
        for speaker, row in sorted(
            samples, key=lambda pair: rank(Path(pair[1]["audio_filepath"]).name)
        ):
            if counts[speaker] >= limit:
                continue
            if subset == "train" and normalise(row["text"]) in held_out:
                continue
            counts[speaker] += 1
            rows.append(row)
        if len(counts) < 5 or not rows:
            raise ValueError(f"{subset} has insufficient distinct speakers")
        (root / f"{subset}.jsonl").write_text(
            "".join(json.dumps(row, ensure_ascii=False) + "\n" for row in rows),
            encoding="utf-8",
        )
        summary[subset] = {"clips": len(rows), "speakers": len(counts)}
    return summary
