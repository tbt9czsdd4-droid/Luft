# pictures.py [name part]: the raw pictures of the README from the dev build "current", in target/ui/readme. Then compose.py. The part "paste" needs nested.sh.
from drive import *
import subprocess, tempfile
from concurrent.futures import ThreadPoolExecutor
only = sys.argv[1:]; SF4 = SF.replace("Threads = 12", "Threads = 4"); GAME = f"{GAMES}/analysed.pgn"
def win(w, h, layout="classic"): return f'[window]\nwidth = {w}\nheight = {h}\nlayout = "{layout}"\n'
def other(a):
    for _ in range(30):
        ws = [x for x in a.windows() if x != a.w]
        if ws: return ws[0]
        time.sleep(.1)
def game(port, name, engine, w, h, layout, plies=34, seconds=8, extra=""):
    a = app(port, engine + win(w, h, layout) + extra, GAME)
    try:
        for _ in range(plies): a.key(RIGHT)
        time.sleep(6.2); a.key(" "); time.sleep(seconds); a.shot().save(f"{OUT}/{name}.png")
    finally: stop(a)
def hero(port):
    """The first picture of the README, at double resolution: Kasparov against Topalov, 1999. Only in nested.sh, with NESTED_WIDTH=2600 NESTED_HEIGHT=1800."""
    if os.environ.get("WAYLAND_DISPLAY") != "luft-nested": raise RuntimeError("start it with nested.sh")
    a = app(port, SF + win(1200, 800) + 'panel_width = 420\n[board]\ntheme = "blue2"\n', f"{GAMES}/kasparov.pgn", nested=True, scale=2)
    try:
        for _ in range(42): a.key(RIGHT)
        time.sleep(5.5); a.key(" "); time.sleep(8); a.shot().save(f"{OUT}/hero.png")
    finally: stop(a)
def retry(port, name, layout):
    a = app(port, SF4 + win(1060, 760, layout), GAME)
    try:
        time.sleep(6.2); a.key("r"); time.sleep(.6); a.shot().save(f"{OUT}/{name}-1.png")
        for i in (2, 3, 4): a.key(" "); time.sleep(.7); a.shot().save(f"{OUT}/{name}-{i}.png")
    finally: stop(a)
def editor(port):
    a = app(port, SF4 + win(1020, 700))
    try:
        a.key("e", CTRL); a.w = other(a); time.sleep(.8); press_at(a, 818, 295); time.sleep(.5); a.shot().save(f"{OUT}/editor-2.png"); press_at(a, 670, 329); time.sleep(.5); a.shot().save(f"{OUT}/editor-1.png")
    finally: stop(a)
def firefox(size, out, page):
    with tempfile.TemporaryDirectory(dir=menus.scratch) as profile:
        subprocess.run(["firefox", "--headless", "--no-remote", "--profile", profile, f"--window-size={size}", "--screenshot", out, f"file://{GAMES}/{page}"], check=True, capture_output=True, timeout=60)
def paste(port):
    """A real Ctrl+V: copies a picture of article.html, pastes it, and puts both into smart-paste.html. Only in nested.sh, so that the user's clipboard stays as it is."""
    if os.environ.get("WAYLAND_DISPLAY") != "luft-nested": raise RuntimeError("start it with nested.sh")
    firefox("540,660", f"{OUT}/article.png", "article.html")
    subprocess.run(["wl-copy", "--type", "image/png"], stdin=open(f"{OUT}/article.png", "rb"), check=True, timeout=10)
    a = app(port, SF4.replace("MultiPV = 4", "MultiPV = 1") + win(910, 660), nested=True)
    try: a.key("v", CTRL); time.sleep(2.5); a.key(" "); time.sleep(3); a.shot().save(f"{OUT}/paste.png")
    finally: stop(a)
    firefox("1630,752", f"{OUT}/smart-paste.png", "smart-paste.html")
def drawings(port):
    a = app(port, SF4 + win(1060, 720) + '[board]\npieces = "merida"\ntheme = "wood"\ncoordinates = "outside"\n', f"{GAMES}/ruy.pgn")
    try:
        for _ in range(21): a.key(RIGHT)
        time.sleep(6.2); a.shot().save(f"{OUT}/drawings.png")
    finally: stop(a)
def preferences(port):
    a = app(port, SF4 + win(1020, 700))
    try:
        a.key(",", CTRL); a.w = other(a); time.sleep(1)
        for i, n in enumerate(("general", "board", "engines", "analysis", "shortcuts")):
            press_at(a, 86, 54 + 38 * i, "SidebarTab"); time.sleep(.7); a.shot().save(f"{OUT}/prefs-{n}.png")
    finally: stop(a)
JOBS = {
    "hero": hero,
    "classic-a": lambda p: game(p, "classic-a", SF4, 1060, 760, "classic"),
    "classic-b": lambda p: game(p, "classic-b", SF4, 1200, 860, "classic"),
    "nibbler-a": lambda p: game(p, "nibbler-a", LC0, 1060, 760, "nibbler"),
    "nibbler-b": lambda p: game(p, "nibbler-b", LC0, 1200, 860, "nibbler"),
    "retry": lambda p: retry(p, "retry", "classic"), "editor": editor, "paste": paste, "drawings": drawings, "preferences": preferences}
t0 = time.time()
with ThreadPoolExecutor(10) as ex:
    fs = {n: ex.submit(f, 9510 + i) for i, (n, f) in enumerate(JOBS.items()) if not only or any(o in n for o in only)}
    for n, f in fs.items():
        try: f.result(); print("ok", n)
        except Exception as e: print("FAILED", n, repr(e)[:400])
print(f"{time.time() - t0:.0f} s")
