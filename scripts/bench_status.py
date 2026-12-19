"""Measure cold processes against isolated, identical repositories (no network)."""
import argparse
import json
import os
from pathlib import Path
import statistics
import subprocess
import tempfile
import time

parser = argparse.ArgumentParser()
parser.add_argument("binary", nargs="+", type=Path)
args = parser.parse_args()
with tempfile.TemporaryDirectory() as temp:
    root = Path(temp)
    config = root / "config"
    config.mkdir()
    env = dict(os.environ, DEV_CONFIG_DIR=str(config), GIT_CONFIG_NOSYSTEM="1",
               GIT_CONFIG_GLOBAL=os.devnull)
    entries = ["version=1"]
    for i in range(16):
        name = f"repo-{i:02d}"
        subprocess.run(["git", "init", "-q", root / name], check=True, env=env)
        entries.append(f"[projects.{name}]\nkind='repo'\npath='{name}'")
    (config / "projects.toml").write_text("\n".join(entries), encoding="utf8")
    (config / "local.toml").write_text(f"root='{root.as_posix()}'\neditor='code'", encoding="utf8")
    # A native no-op gh isolates process wait overhead from network and CLI startup.
    fake = root / ("gh.exe" if os.name == "nt" else "gh")
    fixture = root / "probe.rs"
    fixture.write_text("fn main() {}", encoding="ascii")
    subprocess.run(["rustc", fixture, "-o", fake], check=True)
    env["PATH"] = str(root) + os.pathsep + env["PATH"]
    for binary in args.binary:
        for command in (["gh","doctor"], ["status", "repo-00"], ["status"]):
            samples = []
            for _ in range(6):
                start = time.perf_counter()
                subprocess.run([binary.resolve(), *command], check=True, env=env, stdout=subprocess.DEVNULL)
                samples.append(round((time.perf_counter()-start)*1000, 1))
            print(json.dumps(dict(binary=binary.name, command=command, ms=samples[1:],
                                  median_ms=statistics.median(samples[1:]))))
