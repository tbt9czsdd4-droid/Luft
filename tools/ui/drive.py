# Drives the dev build without a display. Usage in other scripts: from drive import *
import sys, os, time, json, threading
import menus
from menus import App, LC0, handles, move, CTRL, SHIFT, ALT, ESC, LEFT, RIGHT, UP, DOWN
GAMES = f"{menus.tools}/games"; OUT = f"{menus.work}/readme"; BIN = "current"; os.makedirs(OUT, exist_ok=True)
SF = '[[engines]]\nid = "sf"\nname = "Stockfish"\npath = "/usr/bin/stockfish"\n[engines.uci_options]\nThreads = 12\nHash = 512\nMultiPV = 4\n'
here = threading.local(); _popen = menus.subprocess.Popen
def _start(cmd, env, **k):
    if here.dialog: env.update(ZENITY_FILE=here.dialog)
    if here.nested: env.update({k: os.environ[k] for k in ("WAYLAND_DISPLAY", "XDG_RUNTIME_DIR")})
    if here.scale: env.update(SLINT_BACKEND="winit", SLINT_SCALE_FACTOR=str(here.scale))
    return _popen(cmd, env=env, **k)
menus.shutil = type("Copy", (), {"copy": staticmethod(lambda f, d: open(f"{d}/game.pgn", "w").write(open(here.pgn).read()))})
menus.subprocess = type("P", (), {"Popen": staticmethod(_start), "STDOUT": -2})
def app(port, config, pgn=None, dialog_file=None, nested=False, scale=None):
    """Starts the app with a copy of `pgn`; `dialog_file` is what the fake file dialog answers; `nested` lets it use the clipboard of nested.sh; `scale` (only with `nested`) opens a real window there, for sharper pictures."""
    here.pgn, here.dialog, here.nested, here.scale = pgn, dialog_file, nested, scale
    return App(BIN, port, config, "game.pgn" if pgn else None)
def stop(a): a.p.terminate(); a.p.wait()
def click(a, name, n=0): a.call("click_element", elementHandle=handles(a, name)[n])
def found(a, kind):
    """All elements of a component type in the current window, as (label, handle, properties)."""
    root = json.loads(a.call("get_window_properties", windowHandle=a.w)[0]["text"])["rootElementHandle"]
    d = json.loads(a.call("query_element_descendants", elementHandle=root, findAll=True, queryStack=[{"matchDescendants": True}, {"matchElementTypeNameOrBase": kind}])[0]["text"])
    hs = next((v for v in d.values() if isinstance(v, list)), []) if isinstance(d, dict) else d
    out = []
    for h in hs:
        p = json.loads(a.call("get_element_properties", elementHandle=h)[0]["text"]); out.append((p.get("accessibleLabel") or p.get("accessible_label") or "", h, p))
    return out
def press(a, label, kind="Button"):
    all_ = found(a, kind); hit = [h for l, h, _ in all_ if l == label]
    if not hit: raise RuntimeError(f"no {kind} {label!r} in {[l for l, _, _ in all_]}")
    a.call("click_element", elementHandle=hit[0]); time.sleep(.3)
def press_at(a, x, y, kind="Button"):
    """Clicks the smallest element of this type that contains the point."""
    def box(p): q, s = p.get("absolutePosition", {}), p.get("size", {}); return q.get("x", 0), q.get("y", 0), s.get("width", 0), s.get("height", 0)
    hit = [(b[2] * b[3], i, h) for i, (_, h, p) in enumerate(found(a, kind)) for b in [box(p)] if b[0] <= x <= b[0] + b[2] and b[1] <= y <= b[1] + b[3]]
    if not hit: raise RuntimeError(f"no {kind} at {x}, {y}")
    a.call("click_element", elementHandle=min(hit)[2]); time.sleep(.3)
