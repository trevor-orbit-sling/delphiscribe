"""Private Wattle fine-tuning and baseline comparison on one Modal L4."""

import json
import re
import shutil
import subprocess
import sys
import tempfile
from importlib.util import module_from_spec, spec_from_file_location
from pathlib import Path

import modal

HERE = Path(__file__).resolve().parent
BASE_REPO = "nvidia/parakeet-tdt-0.6b-v2"
BASE_REVISION = "1b149a3589351c96ddb101709fe7dd9c7069572f"
RUNTIME_COMMIT = "af4ea6d44ebf23ab6b70b6d698b8bb50d2ec3982"
TDT_LOSS_COMMIT = "4347de898732cb439cb2e343ddbc64fde0420ea9"
TDT_LOSS_URL = (
    f"https://raw.githubusercontent.com/huggingface/transformers/{TDT_LOSS_COMMIT}"
    "/src/transformers/loss/loss_tdt.py"
)
TDT_LOSS_SHA256 = "a800f7704b1103de66ad55ff18a11064eb6fc104e039f52a430258fadbec1b83"
TDT_LOSS_PATH = "/opt/wattle-tdt-loss.py"
ENCODER_LAYERS = 4
LEARNING_RATE = 0.000005

app = modal.App("delphiscribe-wattle")
volume = modal.Volume.from_name("delphiscribe-wattle", create_if_missing=True)
storage = Path("/wattle")
image = (
    modal.Image.debian_slim(python_version="3.11")
    .apt_install(
        "ffmpeg", "libsndfile1", "espeak-ng", "git", "cmake", "ninja-build", "g++"
    )
    .pip_install(
        "torch==2.7.1",
        "torchaudio==2.7.1",
        extra_index_url="https://download.pytorch.org/whl/cu126",
    )
    .pip_install("nemo_toolkit[asr]==2.4.1", "gguf==0.17.1", "jiwer==3.1.0")
    .run_commands(
        "git init /opt/transcribe",
        f"git -C /opt/transcribe fetch --depth 1 https://github.com/handy-computer/transcribe.cpp.git {RUNTIME_COMMIT}",
        "git -C /opt/transcribe checkout --detach FETCH_HEAD",
        "git -C /opt/transcribe submodule update --init --recursive --depth 1",
        "cmake -S /opt/transcribe -B /opt/transcribe/build -G Ninja -DCMAKE_BUILD_TYPE=Release "
        "-DTRANSCRIBE_BUILD_TOOLS=ON -DTRANSCRIBE_BUILD_TESTS=OFF -DTRANSCRIBE_BUILD_EXAMPLES=OFF",
        "cmake --build /opt/transcribe/build --target transcribe-quantize -j 4",
    )
    .pip_install("datasets==3.6.0", "pyarrow==20.0.0", "numpy==1.26.4")
    .run_commands(
        f'''python -c "from urllib.request import urlretrieve; urlretrieve('{TDT_LOSS_URL}', '{TDT_LOSS_PATH}')"''',
        f"printf '%s\\n' '{TDT_LOSS_SHA256}  {TDT_LOSS_PATH}' | sha256sum -c",
    )
    .add_local_file(str(HERE / "prepare.py"), "/root/prepare.py")
)


def smoke_manifests(root):
    import soundfile

    tasks = {
        "train": [
            "The train to Brisbane leaves after lunch.",
            "Please send the invoice on Friday.",
        ],
        "validation": ["Our office is near the railway station."],
        "test": ["The meeting starts at half past three."],
    }
    for subset, texts in tasks.items():
        with (root / f"{subset}.jsonl").open("w") as manifest:
            for index, text in enumerate(texts):
                original = root / f"{subset}-{index}-original.wav"
                audio = root / f"{subset}-{index}.wav"
                subprocess.run(
                    ["espeak-ng", "-v", "en-gb", "-w", str(original), text], check=True
                )
                subprocess.run(
                    [
                        "ffmpeg",
                        "-loglevel",
                        "error",
                        "-i",
                        str(original),
                        "-ar",
                        "16000",
                        "-ac",
                        "1",
                        str(audio),
                    ],
                    check=True,
                )
                print(
                    json.dumps(
                        {
                            "audio_filepath": str(audio),
                            "text": text,
                            "duration": soundfile.info(audio).duration,
                        }
                    ),
                    file=manifest,
                )
    return {split: {"clips": len(texts)} for split, texts in tasks.items()}


def score(model, data, count):
    import jiwer
    from prepare import normalise

    rows = [json.loads(line) for line in data.read_text().splitlines()][:count]
    hypotheses = model.transcribe([row["audio_filepath"] for row in rows], batch_size=8)
    reference = [normalise(row["text"]) for row in rows]
    observed = [
        normalise(item if isinstance(item, str) else item.text) for item in hypotheses
    ]
    return round(100 * jiwer.wer(reference, observed), 3)


def use_torch_tdt(model):
    import torch

    spec = spec_from_file_location("transformers.loss.wattle_tdt", TDT_LOSS_PATH)
    module = module_from_spec(spec)
    spec.loader.exec_module(module)
    config = model.cfg.loss.tdt_kwargs
    durations = list(config.durations)
    blank = model.joint.num_classes_with_blank - 1 - len(durations)

    class TDTLoss(torch.nn.Module):
        reduction = None

        def forward(self, acts, labels, act_lens, label_lens):
            return module.tdt_loss(
                acts[..., : blank + 1],
                acts[..., blank + 1 :],
                labels.long(),
                act_lens.long(),
                label_lens.long(),
                blank,
                durations,
                sigma=float(config.sigma),
                reduction=self.reduction or "none",
            )

    # Keep NeMo's length handling and checkpoint configuration. Replace only
    # the training kernel with the upstream vectorized PyTorch implementation.
    model.loss._loss = TDTLoss()


def export(checkpoint, output):
    with tempfile.TemporaryDirectory() as scratch:
        # The converter selects its architecture from the output directory name.
        variant = Path(scratch) / Path(BASE_REPO).name
        variant.mkdir()
        reference = variant / f"{variant.name}-F32.gguf"
        quantized = variant / output.name
        subprocess.run(
            [
                "python",
                "/opt/transcribe/scripts/convert-parakeet.py",
                str(checkpoint),
                str(reference),
                "--repo-id",
                BASE_REPO,
            ],
            check=True,
        )
        subprocess.run(
            [
                "/opt/transcribe/build/bin/transcribe-quantize",
                str(reference),
                str(quantized),
                "--quant",
                "Q4_K_M",
            ],
            check=True,
        )
        with tempfile.NamedTemporaryFile(dir=output.parent, delete=False) as file:
            staged = Path(file.name)
        try:
            shutil.copyfile(quantized, staged)
            staged.replace(output)
        finally:
            staged.unlink(missing_ok=True)


def run_directory(run_id, smoke):
    if not re.fullmatch(r"[a-z0-9][a-z0-9-]{0,63}", run_id):
        raise ValueError("Use a short lowercase run ID.")
    return storage / ("smoke" if smoke else "runs") / run_id


@app.function(
    image=image, cpu=4, memory=16384, timeout=1200, volumes={"/wattle": volume}
)
def export_run(run_id: str, smoke: bool):
    out = run_directory(run_id, smoke)
    candidate = out / "wattle.nemo"
    if not candidate.is_file() or not (out / "metrics.json").is_file():
        raise FileNotFoundError(f"No scored checkpoint found under {out}")
    artifact = out / "wattle-en-au-Q4_K_M.gguf"
    export(candidate, artifact)
    volume.commit()
    return str(artifact.relative_to(storage))


@app.function(
    image=image,
    gpu="L4",
    cpu=4,
    memory=32768,
    timeout=3600,
    volumes={"/wattle": volume},
    max_containers=1,
)
def train(archive: str, run_id: str, max_steps: int = 120, smoke: bool = False):
    if not 1 <= max_steps <= 2500:
        raise ValueError("Choose 1 to 2,500 training steps.")
    source = storage / "input" / Path(archive).name
    if not smoke and not source.is_file():
        raise FileNotFoundError(f"Upload the Mozilla archive to {source} first.")
    out = run_directory(run_id, smoke)
    out.mkdir(parents=True)

    sys.path.insert(0, "/root")
    import torch
    from huggingface_hub import hf_hub_download
    from lightning.pytorch import Callback, Trainer, seed_everything
    from nemo.collections.asr.models import ASRModel
    from omegaconf import OmegaConf, open_dict
    from prepare import DATASET, prepare

    seed_everything(42, workers=True)
    torch.set_float32_matmul_precision("high")
    checkpoint = hf_hub_download(
        BASE_REPO,
        "parakeet-tdt-0.6b-v2.nemo",
        revision=BASE_REVISION,
        cache_dir=storage / "base",
    )
    with tempfile.TemporaryDirectory() as scratch:
        data = Path(scratch)
        subsets = smoke_manifests(data) if smoke else prepare(source, data)
        model = ASRModel.restore_from(checkpoint, map_location="cpu").cuda()
        model.wer.log_prediction = False
        model.eval()
        baseline = score(model, data / "test.jsonl", 400)
        if not smoke:
            print(f"Frozen Parakeet held-out WER: {baseline}%", flush=True)

        steps = 1 if smoke else max_steps
        use_torch_tdt(model)
        model.requires_grad_(False)
        model.encoder.layers[-ENCODER_LAYERS:].requires_grad_(True)
        batch_norms = [
            layer
            for layer in model.encoder.modules()
            if isinstance(layer, torch.nn.BatchNorm1d)
        ]
        for layer in batch_norms:
            layer.requires_grad_(False)

        class FreezeBatchStatistics(Callback):
            def on_train_batch_start(self, trainer, pl_module, batch, batch_idx):
                for layer in batch_norms:
                    layer.eval()

        trainer = Trainer(
            accelerator="gpu",
            devices=1,
            precision="bf16-mixed",
            max_steps=steps,
            gradient_clip_val=1.0,
            accumulate_grad_batches=1 if smoke else 3,
            check_val_every_n_epoch=None,
            val_check_interval=min(250, steps),
            limit_val_batches=1 if smoke else 16,
            num_sanity_val_steps=0,
            logger=False,
            callbacks=[FreezeBatchStatistics()],
            enable_checkpointing=False,
            log_every_n_steps=25,
        )
        model.set_trainer(trainer)
        for split, setup in (
            ("train", model.setup_training_data),
            ("validation", model.setup_validation_data),
        ):
            setup(
                OmegaConf.create(
                    {
                        "manifest_filepath": str(data / f"{split}.jsonl"),
                        "sample_rate": 16000,
                        "batch_size": 2 if smoke else 4,
                        "shuffle": split == "train",
                        "num_workers": 0 if smoke else 4,
                        "pin_memory": True,
                        "max_duration": 15,
                        "min_duration": 0.8,
                    }
                )
            )
        with open_dict(model.cfg):
            model.cfg.optim = OmegaConf.create(
                {
                    "name": "adamw",
                    "lr": LEARNING_RATE,
                    "weight_decay": 0.001,
                }
            )
        model.train()
        trainer.fit(model)
        model.eval()
        adapted = score(model, data / "test.jsonl", 400)
        candidate = out / "wattle.nemo"
        model.save_to(str(candidate))
        report = {
            "base": BASE_REPO,
            "base_revision": BASE_REVISION,
            "training_loss": f"transformers.tdt_loss@{TDT_LOSS_COMMIT}",
            "trainable_encoder_layers": ENCODER_LAYERS,
            "learning_rate": LEARNING_RATE,
            "data": "synthetic smoke fixtures" if smoke else DATASET,
            "splits": subsets,
            "steps": trainer.global_step,
            "test_limit": 400,
            "base_wer_pct": baseline,
            "adapted_wer_pct": adapted,
        }
        (out / "metrics.json").write_text(json.dumps(report, indent=2) + "\n")
        volume.commit()
        export(candidate, out / "wattle-en-au-Q4_K_M.gguf")
        volume.commit()
        return report


@app.local_entrypoint()
def main(
    archive: str = "en-au.tar.gz",
    run_id: str = "wattle-01",
    max_steps: int = 120,
    smoke: bool = False,
):
    print(json.dumps(train.remote(archive, run_id, max_steps, smoke), indent=2))


@app.local_entrypoint()
def reexport(run_id: str, smoke: bool = False):
    print(export_run.remote(run_id, smoke))
