# nested.sh python3 gate.py: the release build against the installed copy: wakeups at rest (all at once), then start time in turns (alone). About 65 s.
import os, re, statistics as st, subprocess, sys, tempfile, threading, time
root = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))); S = f"{root}/target/ui/tmp"; os.makedirs(S, exist_ok=True)
OLD, NEW = os.path.expanduser("~/.local/bin/luft"), root + "/target/release/luft"
KINDS = {"Installed": (OLD, ""), "Classic": (NEW, ""), "Nibbler": (NEW, '[window]\nlayout = "nibbler"\n')}
def start(kind, **extra):
    path, window = KINDS[kind]; tmp = tempfile.mkdtemp(dir=S)
    open(f"{tmp}/config.toml", "w").write('version = 1\n' + window + '[[engines]]\nid = "a"\nname = "A"\npath = "/nonexistent/a"\n')
    env = dict(os.environ, LUFT_CONFIG=f"{tmp}/config.toml", LUFT_ASSETS_DIR=f"{root}/assets", SLINT_BACKEND="winit-software", **extra)
    return subprocess.Popen([path, f"{root}/tests/fixtures/lichess_game.pgn"], env=env, stdout=subprocess.DEVNULL, stderr=subprocess.PIPE if extra else subprocess.DEVNULL)
def switches(pid):
    return sum(int(l.split()[1]) for t in os.listdir(f"/proc/{pid}/task") for l in open(f"/proc/{pid}/task/{t}/status") if "ctxt" in l)
ps = []
for _ in range(3):
    for k in KINDS: ps.append((k, start(k))); time.sleep(.3)
time.sleep(9)  # the "Opened" message goes away after 6 s
a = [switches(p.pid) for _, p in ps]; time.sleep(8); b = [switches(p.pid) for _, p in ps]
for k in KINDS: print(f"{k:9} wakeups in 8 s at rest", [y - x for (n, _), x, y in zip(ps, a, b) if n == k], "all running", all(p.poll() is None for n, p in ps if n == k))
for _, p in ps: p.terminate(); p.wait()
def run(k):
    t = time.perf_counter(); p = start(k, WAYLAND_DEBUG="1"); first = []
    def read():
        for l in p.stderr:
            if not first and re.search(rb"attach\((Some\()?wl_buffer", l): first.append((time.perf_counter() - t) * 1000)
    th = threading.Thread(target=read); th.start(); time.sleep(.8); p.terminate(); _, _, ru = os.wait4(p.pid, 0); p.returncode = 0; th.join()
    return (ru.ru_utime + ru.ru_stime) * 1000, (first or [float("nan")])[0]
r = {k: [] for k in KINDS}; names = list(KINDS)
for i in range(17):
    for k in names[i % 3:] + names[:i % 3]:
        x = run(k); i and r[k].append(x)
for j, what in enumerate(("CPU ms of a start", "first picture ms")):
    for k, v in r.items(): x = sorted(y[j] for y in v); print(f"{k:9} {what:18} median {st.median(x):6.1f}  middle half {x[4]:.1f} to {x[11]:.1f}")
