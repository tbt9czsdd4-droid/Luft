# layout.py <before tag> <after tag> [name part]: two dev builds (build.sh) through the same steps, compared pixel by pixel.
# Pictures that differ are saved in target/ui/layout, and one sheet per scenario for looking at.
import sys, time, os, json
OLD, NEW = sys.argv[1:3]; only = sys.argv[3:]
from concurrent.futures import ThreadPoolExecutor
from PIL import Image, ImageChops
import menus
from menus import App, move, ENGINES, FAKE, CTRL, ESC, RIGHT, LEFT, UP, DOWN
# Since M21.6 the graph is a component of its own.
def handles(a, ident): return menus.handles(a, ident) or (menus.handles(a, "EvalGraphPanel::eval-plot") if ident == "MainWindow::eval-plot" else [])
OUT = f"{menus.work}/layout"; os.makedirs(OUT, exist_ok=True)
HOME, END, TAB = (LEFT, "\u0010"), (RIGHT, "\u0010"), "\t"
SIZES = {"normal": (1020, 700, None), "large": (1720, 1000, None), "small": (640, 420, None), "wide": (1409, 1058, 700)}
MISSING = set()
def config(size, below, engines):
    w, h, p = SIZES[size]
    return engines + f"[window]\nwidth = {w}\nheight = {h}\n" + (f"panel_width = {p}\n" if p else "") + ("[general]\nopening_name_position = \"below_moves\"\n" if below else "")
def place(a, e):
    d = json.loads(a.call("get_element_properties", elementHandle=e)[0]["text"]); p, z = d.get("absolutePosition", {}), d.get("size", {})
    return p.get("y", 0), p.get("x", 0), z.get("width", 0), z.get("height", 0)
def steps(kind, size):
    w, h, p = SIZES[size]; pw = p or max(260, min(340, w * .31)); left = w - 8 - pw
    key = lambda *k: lambda a: [a.key(*x) if isinstance(x, tuple) else a.key(x) for x in k]
    def el(ident, n=0, **how):  # clicks the n-th element with this id; None when there is none
        def f(a):
            e = sorted(handles(a, ident), key=lambda e: place(a, e))  # by place: the order in the tree may change
            if e: a.call("click_element", elementHandle=e[n if -len(e) <= n < len(e) else -1], **how)
            else: MISSING.add(ident)
        return f
    at = lambda x, y: {"x": x, "y": y}
    def retry_chip(a):
        chips = [e for e in handles(a, "NagChip::touch") if round(place(a, e)[2]) == 34]
        if chips: a.call("click_element", elementHandle=max(chips, key=lambda e: place(a, e)))
        else: MISSING.add("Retry")
    def hover_plot(a):
        y, x, pw, ph = place(a, handles(a, "MainWindow::eval-plot")[0]); move(a, x + pw * .4, y + ph / 2)
    wheel = lambda x, y, dy: lambda a: a.call("dispatch_pointer_scroll", windowHandle=a.w, position=at(x, y), deltaX=0, deltaY=dy)
    list_y = min(h - 300, 200) if h > 500 else 160
    if kind == "start":
        return [("start", key()), ("comment typed at the root", el("MainWindow::comment-input")), ("typing", key("a", "b", " ", "c")), ("tab", key(TAB, "x")), ("back", key(ESC, RIGHT)), ("retry without a game", key("r"))]
    if kind == "engine":
        return [("closed message", el("MainWindow::dismiss-touch")), ("moves", key(*[RIGHT] * 7)), ("engine", lambda a: (a.key(" "), time.sleep(.9))), ("last move", key(END)), ("threat", lambda a: (a.key("t"), time.sleep(.6))), ("exclude", lambda a: (a.key("t"), a.key("x"), time.sleep(.6))), ("retry with engine", key("r")), ("leave", key(ESC)), ("engine off", lambda a: (a.key(" "), time.sleep(.4)))]
    return [("opened", key()), ("closed message", el("MainWindow::dismiss-touch")), ("5 moves", key(*[RIGHT] * 5)), ("mistake", key(RIGHT)), ("variation", key(DOWN)), ("in the variation", key(RIGHT, RIGHT)),
        ("last move", key(END)), ("wheel up", wheel(left + 100, list_y, 120)), ("wheel down", wheel(left + 100, list_y, -400)), ("wheel at the end", wheel(left + 100, list_y, -4000)), ("first move", key(HOME)),
        ("click a move", el("MoveCell::touch", 2)), ("click right column", el("MoveCell::touch", 7)), ("menu of a move", el("MoveCell::touch", 3, button="Right")), ("menu closed", key(ESC)),
        ("hover the graph", hover_plot), ("click the graph", el("MainWindow::eval-plot")), ("away", lambda a: move(a, 200, 5)),
        ("click Retry", retry_chip), ("leave it", key(ESC)), ("retry", key("r")), ("wrong answer", key(RIGHT)), ("leave", key(ESC)),
        ("comment", el("MainWindow::comment-input")), ("typing", key("a", "b")), ("done", key(ESC)), ("delete", key(HOME, RIGHT, RIGHT, "\u0008")), ("flip", key("f"))]
def run(tag, port, kind, size, below):
    a = App(tag, port, config(size, below, FAKE if kind == "engine" else ENGINES), None if kind == "start" else "retry_check.pgn"); shots = []
    try:
        for name, f in steps(kind, size):
            f(a); time.sleep(.3); shots.append((name, a.shot()))
    finally: a.p.terminate(); a.p.wait()
    return shots, open(a.cfg).read().replace(a.tmp, ""), open(f"{a.tmp}/log").read().replace(a.tmp, "").replace(str(port), "")
def main():
    t0 = time.time(); port = 9100; jobs = []; bad = total = 0
    todo = [(k, s, False) for k in ("start", "game", "engine") for s in SIZES] + [("game", "normal", True), ("game", "small", True)]
    todo = [t for t in todo if not only or any(o in f"{t[0]}-{t[1]}{'-below' if t[2] else ''}" for o in only)]
    with ThreadPoolExecutor(14) as ex:
        for t in todo:
            jobs.append((f"{t[0]}-{t[1]}{'-below' if t[2] else ''}", ex.submit(run, OLD, port, *t), ex.submit(run, NEW, port + 1, *t))); port += 2
        for name, b, c in jobs:
            try: (b, bc, bl), (c, cc, cl) = b.result(), c.result()
            except Exception as e: print("CRASHED", name, repr(e)[:300]); bad += 1; continue
            wrong = []
            for i, ((n, x), (_, y)) in enumerate(zip(b, c)):
                box = ImageChops.difference(x, y).getbbox() if x.size == y.size else "size"
                if box: wrong.append(f"{i} {n} {box}"); x.save(f"{OUT}/{name}-{i:02}.before.png"); y.save(f"{OUT}/{name}-{i:02}.after.png")
            same = [n for (_, x), (n, y) in zip(c, c[1:]) if x.tobytes() == y.tobytes()]
            cols = 7; tw = 400; th = round(tw * c[0][1].height / c[0][1].width); sheet = Image.new("RGB", (cols * tw, -(-len(c) // cols) * th))
            for i, (_, y) in enumerate(c): sheet.paste(y.resize((tw, th), Image.LANCZOS), (i % cols * tw, i // cols * th))
            sheet.save(f"{OUT}/sheet-{name}.png")
            print(f"{name}: {len(c)} pictures, {len(wrong)} differ, config {bc == cc}, log {bl == cl}, no effect: {same}", *wrong[:8], sep="\n    " if wrong else " ")
            total += len(c); bad += len(wrong) + (bc != cc) + (bl != cl)
    print("not found:", MISSING)
    print(f"{total} pictures, {'ALL EQUAL' if not bad else str(bad) + ' DIFFERENCES'}, {time.time() - t0:.0f} s"); sys.exit(bad > 0)
main()
