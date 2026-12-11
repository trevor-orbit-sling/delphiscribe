#!/usr/bin/env python3
"""Replay public speech through the packaged local streaming engine."""

import argparse
import base64
import hashlib
import json
import os
from pathlib import Path
import re
import subprocess
import tempfile
import sys
import time
import urllib.request
import wave

LIVE = json.loads(Path(__file__).with_name("live-english.json").read_text())
MODEL_FILE, MODEL_URL, MODEL_SHA = LIVE["filename"], LIVE["url"], LIVE["sha256"]
WAV_URL = "https://raw.githubusercontent.com/handy-computer/transcribe.cpp/v0.5.2/samples/jfk.wav"
WAV_SHA = "59dfb9a4acb36fe2a2affc14bacbee2920ff435cb13cc314a08c13f66ba7860e"


def obtain(path: Path, url: str, sha: str, allow_download: bool) -> Path:
    if allow_download and not path.is_file():
        with urllib.request.urlopen(url, timeout=90) as source, path.open("wb") as output:
            while block := source.read(1024 * 1024):
                output.write(block)
    with path.open("rb") as source:
        actual = hashlib.file_digest(source, "sha256").hexdigest()
    if actual != sha:
        raise RuntimeError(f"Unexpected content in {path}")
    return path


def commands(path: Path) -> str:
    messages = [{"op": "start", "id": 1}]
    with wave.open(str(path), "rb") as source:
        if (source.getframerate(), source.getnchannels(), source.getsampwidth()) != (16_000, 1, 2):
            raise RuntimeError("Expected mono 16 kHz signed PCM16 WAV.")
        while chunk := source.readframes(1280):
            messages.append({"op": "audio", "id": 1, "pcm": base64.b64encode(chunk).decode("ascii")})
    messages.extend([
        {"op": "finish", "id": 1},
        {"op": "start", "id": 2},
        {"op": "cancel", "id": 2},
        {"op": "start", "id": 3},
        {"op": "finish", "id": 3},
    ])
    return "".join(json.dumps(message) + "\n" for message in messages)


def verify(output: str) -> tuple[int, str]:
    transcript = ""
    live_events = 0
    events = [json.loads(line) for line in output.splitlines()]
    if not events or events[0] != {"event": "ready"}:
        raise RuntimeError(f"Engine did not become ready: {events[:1]}")
    finished = None
    cancelled = False
    empty_finished = False
    for event in events:
        kind = event["event"]
        if kind == "error":
            raise RuntimeError(event["message"])
        if event.get("id") == 1 and kind == "text":
            live_events += 1
            transcript += event["delta"]
            if transcript != event["full"]:
                raise RuntimeError("Transcript deltas were not an exact append-only prefix.")
        if event.get("id") == 1 and kind == "finished":
            finished = event
        if event.get("id") == 2 and kind == "cancelled":
            cancelled = True
        if event.get("id") == 3 and kind == "finished":
            if event["text"] or event["needs_recovery"]:
                raise RuntimeError("A new recording inherited text from a previous one.")
            empty_finished = True
    words = " ".join(re.findall(r"[A-Za-z]+", transcript.lower()))
    if live_events < 3 or not finished or finished["needs_recovery"] or finished["text"] != transcript:
        raise RuntimeError("The engine did not stream stable words and flush the matching tail.")
    if "what your country can do for you" not in words or not words.endswith("your country"):
        raise RuntimeError(f"Transcript did not match the public speech fixture: {transcript}")
    if not cancelled:
        raise RuntimeError("Cancellation was not acknowledged.")
    if not empty_finished:
        raise RuntimeError("The engine could not start and finish again after cancelling.")
    return live_events, transcript


def install_with_app(app: Path) -> Path:
    """On a fresh native runner, exercise the actual packaged first-launch installer."""
    if sys.platform == "win32":
        data = Path(os.environ["LOCALAPPDATA"]) / "DelphiScribe"
    elif sys.platform == "darwin":
        data = Path.home() / "Library/Application Support/DelphiScribe"
    else:
        raise RuntimeError("Expected a Windows or Mac app.")
    if data.exists():
        raise RuntimeError(f"First-launch check requires a fresh app data folder: {data}")
    destination = data / "models" / "verified" / MODEL_FILE
    process = subprocess.Popen([str(app.resolve())])
    try:
        deadline = time.monotonic() + 300
        while not destination.is_file():
            if process.poll() is not None:
                raise RuntimeError(f"App exited during setup: {process.returncode}")
            if time.monotonic() >= deadline:
                raise TimeoutError("The app did not automatically install Live English in five minutes.")
            time.sleep(1)
        if destination.stat().st_size != LIVE["bytes"]:
            raise RuntimeError("Settings published an incomplete model file.")
        print("First launch installed Live English.", flush=True)
    finally:
        if process.poll() is None:
            if sys.platform == "win32":
                subprocess.run(["taskkill", "/PID", str(process.pid), "/T", "/F"], check=False)
            else:
                process.terminate()
            process.wait(timeout=15)
    return destination


def main() -> None:
    parser = argparse.ArgumentParser(description=__doc__)
    parser.add_argument("engine", type=Path)
    parser.add_argument("runtime", type=Path)
    source = parser.add_mutually_exclusive_group()
    source.add_argument("--model", type=Path)
    source.add_argument("--install-with-app", type=Path)
    parser.add_argument("--wav", type=Path)
    args = parser.parse_args()

    with tempfile.TemporaryDirectory() as scratch:
        temporary = Path(scratch)
        selected = install_with_app(args.install_with_app) if args.install_with_app else args.model
        model = obtain(selected or temporary / MODEL_FILE, MODEL_URL, MODEL_SHA, selected is None)
        wav = obtain(args.wav or temporary / "jfk.wav", WAV_URL, WAV_SHA, args.wav is None)
        result = subprocess.run(
            [args.engine.resolve(), "--runtime", args.runtime.resolve(), "--model", model.resolve()],
            input=commands(wav),
            text=True,
            encoding="utf-8",
            capture_output=True,
            timeout=240,
        )
        if result.returncode:
            raise RuntimeError(f"Engine exited {result.returncode}: {result.stderr}\n{result.stdout}")
        updates, transcript = verify(result.stdout)
        print(f"{updates} append-only updates. Final transcript: {transcript}")


if __name__ == "__main__":
    main()
