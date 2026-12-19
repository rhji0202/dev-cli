"""End-to-end managed installation, activation and recovery against a signed local feed."""
import argparse
import hashlib
import json
import os
from pathlib import Path
import subprocess
import tempfile
import time
import zipfile

from release import Ed25519PrivateKey, TARGETS, feed, package, suffix


def check(binary, *args, success=True, env=None):
    result = subprocess.run([binary, *args], env=env, stdout=subprocess.PIPE, stderr=subprocess.STDOUT, timeout=35)
    assert (result.returncode == 0) == success, (args, result.returncode, result.stdout)
    return result.stdout.decode("utf8", errors="replace").strip()


def smoke(target, old, new, installer, keep):
    ext = suffix(target)
    current = check(new, "--version").removeprefix("dev ")
    key = Ed25519PrivateKey.generate()
    with tempfile.TemporaryDirectory() as directory:
        root = Path(directory).resolve()
        config = root / "cfg"
        config.mkdir()
        (config / "projects.toml").write_text("version=1\n[projects.widget]\nkind='repo'\npath='.'\n", encoding="utf8")
        (config / "local.toml").write_text(f"root='{root.as_posix()}'\neditor='code'\n", encoding="utf8")
        (config / "env.toml").write_text("[widget]\nTOKEN='fixture-only'\n", encoding="utf8")
        saved = {p.name:p.read_bytes() for p in config.iterdir()}
        env = dict(os.environ, DEV_CONFIG_DIR=str(config))
        feed_dir = root / "feed"
        out = root / "package"
        archive = package(out, target, "0.9.0", old, installer, key)
        clean_zip = archive.read_bytes()
        assert package(out, target, "0.9.0", old, installer, key).read_bytes() == clean_zip
        unpack = root / "unpacked"
        with zipfile.ZipFile(archive) as z:
            z.extractall(unpack)
        setup = unpack / ("dev-install"+ext)
        setup.chmod(0o700)
        feed(feed_dir, target, current, new, key)
        prefix = root / "install"
        check(setup, prefix, "--local-source", feed_dir, "--public-key", key.public_key().public_bytes_raw().hex(), env=env)
        app = prefix / ("dev"+ext)
        run = lambda *a, **kw: check(app, *a, env=env, **kw)
        assert run("--version") == "dev 0.9.0"
        assert current in run("update")
        pointer = prefix / "installation.json"
        baseline = pointer.read_bytes()
        manifest = feed_dir / f"manifest-{target}.json"
        sig = manifest.with_suffix(".json.sig")
        payload = feed_dir / ("dev-"+target+ext)
        original = (manifest.read_bytes(), sig.read_bytes(), payload.read_bytes())
        def reset():
            for p,b in zip((manifest,sig,payload),original):
                p.write_bytes(b)
        def reject():
            run("update","apply",success=False)
            assert pointer.read_bytes() == baseline
            reset()
        sig.write_text("00"*64)
        reject()
        payload.write_bytes(original[2][:-64])
        reject()
        data = bytearray(original[2])
        data[-5] ^= 1
        payload.write_bytes(data)
        reject()
        def signed(**fields):
            manifest.write_text(json.dumps(dict(json.loads(original[0]), **fields)), encoding="utf8")
            sig.write_text(key.sign(manifest.read_bytes()).hex())
        for other in [t for t in TARGETS if t!=target]:
            signed(target=other)
            reject()
        invalid = b"invalid native image"
        payload.write_bytes(invalid)
        signed(size=len(invalid),sha256=hashlib.sha256(invalid).hexdigest())
        reject()
        signed(version="9.9.9")
        reject()  # signed executable reports the wrong version
        for version in ("0.8.0","0.9.0"):
            signed(version=version)
            run("update","apply")
            assert pointer.read_bytes()==baseline
        reset()
        feed_dir.rename(root/"offline")
        reject_offline = run("update","apply",success=False)
        assert reject_offline and pointer.read_bytes()==baseline
        (root/"offline").rename(feed_dir)
        live = subprocess.Popen([app,"env","set","widget","TEMP","--stdin"],stdin=subprocess.PIPE,
                                stdout=subprocess.PIPE,stderr=subprocess.PIPE,env=env)
        try:
            procs=[subprocess.Popen([app,"update","apply"],stdout=subprocess.PIPE,stderr=subprocess.PIPE,env=env) for _ in range(4)]
            for p in procs:
                p.communicate(timeout=35)
            assert any(p.returncode==0 for p in procs)
            assert run("--version") == f"dev {current}" and live.poll() is None
        finally:
            live.communicate(b"fixture\n",timeout=15)
        assert live.returncode==0
        run("env","remove","widget","TEMP")
        run("update","rollback")
        assert run("--version")=="dev 0.9.0"
        # Explicit opt-in. A normal command triggers a detached worker.
        run("update","auto","on")
        run("list")
        deadline=time.monotonic()+30
        while time.monotonic()<deadline:
            if json.loads(pointer.read_bytes())["active"]["version"]==current:
                break
            time.sleep(.1)
        assert run("--version")==f"dev {current}"
        run("update","auto","off")
        for name in ("projects.toml","local.toml"):
            assert (config/name).read_bytes()==saved[name]
        assert run("env","list","widget")=="widget: 환경 변수 1개\nTOKEN=********"
        # Recreate the current installer ZIP and test its initial installation.
        stable = package(out,target,current,new,installer,key)
        with zipfile.ZipFile(stable) as z:
            z.extractall(unpack)
        setup.chmod(0o700)
        second=root/"fresh"
        check(setup,second,"--local-source",feed_dir,"--public-key",key.public_key().public_bytes_raw().hex(),env=env)
        assert check(second/("dev"+ext),"--version",env=env)==f"dev {current}"
        # The installer refuses a release folder whose SHA256SUMS signature or ZIP checksum fails.
        public = key.public_key().public_bytes_raw().hex()
        sums = out/"SHA256SUMS"
        sums.write_bytes(f"{hashlib.sha256(stable.read_bytes()).hexdigest()}  {stable.name}\n".encode())
        verified = root/"verified"
        def install_release(success):
            check(setup,verified,"--release",out,"--local-source",feed_dir,"--public-key",public,env=env,success=success)
            assert verified.exists()==success
        (out/"SHA256SUMS.sig").write_text("00"*64)
        install_release(False)
        (out/"SHA256SUMS.sig").write_text(key.sign(sums.read_bytes()).hex())
        stable.write_bytes(stable.read_bytes()+b"\0")
        install_release(False)
        stable.write_bytes(stable.read_bytes()[:-1])
        install_release(True)
        state = json.loads((verified/"installation.json").read_bytes())
        assert state["auto"] and state["last_attempt"]>0
        if keep:
            keep.mkdir(exist_ok=True,parents=True)
            (keep/stable.name).write_bytes(stable.read_bytes())
            (keep/"test-public-key.hex").write_text(key.public_key().public_bytes_raw().hex())
        print(f"{target}: package, verified install, 0.9 -> {current}, auto, rollback and rejection cases passed")


if __name__=="__main__":
    parser=argparse.ArgumentParser()
    parser.add_argument("target",choices=TARGETS)
    parser.add_argument("old",type=Path)
    parser.add_argument("new",type=Path)
    parser.add_argument("installer",type=Path)
    parser.add_argument("--keep",type=Path)
    a=parser.parse_args()
    smoke(a.target,a.old,a.new,a.installer,a.keep)
