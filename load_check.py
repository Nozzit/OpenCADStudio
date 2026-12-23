import hashlib, json, os, re, subprocess, sys, tempfile, time
from pathlib import Path

root = Path(tempfile.mkdtemp())
plugins = root / "plugins"
ext, prefix = sys.argv[1], "" if sys.argv[1] == "dll" else "lib"
lock = {"version": 1, "plugins": {}}
for pid, crate, toml in (("openaec.open-infra", "open_infra", "plugin.toml"), ("openaec.open-infra-civiel", "open_infra_civiel", "civiel/plugin.toml")):
    folder = plugins / pid
    folder.mkdir(parents=True)
    data = Path(f"target/release/{prefix}{crate}.{ext}").read_bytes()
    text = Path(toml).read_text(encoding="utf-8").replace("__RUSTC_VERSION__", subprocess.check_output(["rustc", "--version"], text=True).strip())
    version = re.search(r'^version = "([^"]+)"', text, re.M)[1]
    (folder / f"{prefix}{crate}.{ext}").write_bytes(data)
    (folder / "plugin.toml").write_text(text, encoding="utf-8")
    lock["plugins"][pid] = {"sha256": hashlib.sha256(data).hexdigest(), "library": f"{prefix}{crate}.{ext}", "version": version,
                            "repository": "OpenAEC-Foundation/Open-Infra-Studio", "release_tag": "v" + version}
(plugins / "plugin.lock.json").write_text(json.dumps(lock))
env = dict(os.environ, OCS_PLUGINS_DIR=str(plugins), APPDATA=str(root), HOME=str(root), XDG_CONFIG_HOME=str(root))
host = subprocess.Popen([os.environ["OCS_BIN"], "--serve"], stdin=subprocess.PIPE, stdout=subprocess.PIPE, text=True, encoding="utf-8", env=env)

def ask(**request):
    host.stdin.write(json.dumps(request) + "\n")
    host.stdin.flush()
    return json.loads(host.stdout.readline())

print("banner", host.stdout.readline()[:300])
print("new", ask(op="new"))
installed = {p["id"]: (p["version"], p["status"], p["error"]) for p in ask(op="plugins", protocol=1)["installed"]}
print("installed", installed)
for line, name in (("GIS_SITE RD 104900 425350 300 300 Check", "gis"), ("CIV_ALIGNMENT PI=104860,425320;104900,425340;104940,425320 R=30 NAAM=As1", "civ")):
    ask(op="run", cmd=f"{line} ID={name}")
    end, found = time.time() + 60, []
    while not found and time.time() < end:
        ask(op="query", limit=1)
        time.sleep(0.2)
        found = list(root.rglob(f"api/{name}.json"))
    answer = json.loads(found[0].read_text(encoding="utf-8")) if found else {"ok": False, "message": "no answer"}
    print(name, answer)
    assert answer["ok"], line
host.kill()
assert all(installed[pid][1] == "loaded" for pid in lock["plugins"]), installed
print("BOTH PLUGINS LOAD AND ANSWER")
