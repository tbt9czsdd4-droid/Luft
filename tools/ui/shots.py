# shots.py <tag> [name part]: a dev build in the Nibbler layout in four sizes, in a long game with the engine off, Stockfish, and Lc0 (30 s). Pictures: target/ui/nibbler/<size>-<state>.png
import sys, time, os, threading
TAG = sys.argv[1]; only = sys.argv[2:]
from concurrent.futures import ThreadPoolExecutor
import menus
from menus import App, LC0, RIGHT
OUT = f"{menus.work}/nibbler"; os.makedirs(OUT, exist_ok=True)
SF = '[[engines]]\nid = "sf"\nname = "Stockfish 18"\npath = "/usr/bin/stockfish"\n[engines.options]\nMultiPV = 3\n'
LC0 += "[analysis]\nmcts_lines = 12\n"
SIZES = {"now": (1625, 1202, "bottom_height = 361\n"), "big": (1469, 1165, ""), "normal": (1020, 700, ""), "small": (640, 420, "")}
gpu = threading.Semaphore(3); spawn = threading.Lock()
# Moves, comments with evaluations, and variations of a well-known game; the evaluations are invented.
MOVES = "e4 d6 d4 Nf6 Nc3 g6 Be3 Bg7 Qd2 c6 f3 b5 Nge2 Nbd7 Bh6 Bxh6 Qxh6 Bb7 a3 e5 O-O-O Qe7 Kb1 a6 Nc1 O-O-O Nb3 exd4 Rxd4 c5 Rd1 Nb6 g3 Kb8 Na5 Ba8 Bh3 d5 Qf4+ Ka7 Rhe1 d4 Nd5 Nbxd5 exd5 Qd6 Rxd4 cxd4 Re7+ Kb6 Qxd4+ Kxa5 b4+ Ka4 Qc3 Qxd5 Ra7 Bb7 Rxb7 Qc4 Qxf6 Kxa3 Qxa6+ Kxb4 c3+ Kxc3 Qa1+ Kd2 Qb2+ Kd1 Bf1 Rd2 Rd7 Rxd7 Bxc4 bxc4 Qxh8 Rd3 Qa8 c3 Qa4+ Ke1 f4 f5 Kc1 Rd2 Qa7".split()
EVALS = [.3,.5,.5,.5,.5,.6,.5,.6,.6,.7,.6,.7,.5,.6,.5,.6,.6,.7,.4,.5,.4,.5,.4,.4,.2,.3,.3,.2,.2,.2,.0,.1,-.1,.0,-.2,-.1,-.2,-.1,-.3,-.2,-.4,-.3,-.3,-.3,-.3,-.3,-1.1,3.4,3.3,3.6,3.5,3.7,3.6,3.9,2.4,2.9,3.0,3.3,3.2,4.6,4.5,5.2,5.1,5.4,5.3,5.8,5.7,6.2,6.1,6.6,6.6,7.0,6.9,7.4,7.3,7.8,7.8,8.2,8.1,8.6,8.5,9.1,8.9,9.4,9.3,9.9,9.8]
NAGS = {47: "?!", 48: "??", 55: "?", 60: "?"}
SIDE = {4: "(2... g6 3. Nc3 Bg7 4. Be3 a6)", 20: "(10... a6 11. Nc1 c5)", 47: "(24. Bg2 Rhe8 25. Rxe8 Qxf4)", 48: "(24... Kb6 25. b4 Qxf4 26. Rxf4 Nxd5 27. Rxf7 cxb4 28. axb4 Nxb4)", 50: "(25... Kb8 26. Qxd4 Nd7 27. Bxd7 Bxd5)", 55: "(28. Ra7 Bb7 29. Rxb7 Qxd5 30. Rb6)", 60: "(30... Rhe8 31. Rb6 Ra8 32. Bf1)", 62: "(31... Rd1+ 32. Kb2 Ra8 33. Qb6)", 72: "(36... Qxf1 37. Qc2+ Ke1 38. Re7+)"}
def game():
    out = ['[Event "Long game"]\n[White "White player"]\n[Black "Black player"]\n[Result "1-0"]\n\n']
    for i, (m, e) in enumerate(zip(MOVES, EVALS), 1):
        out.append(f"{(i + 1) // 2}{'.' if i % 2 else '...'} {m}{NAGS.get(i, '')} {{ [%eval {e}] }} " + (SIDE[i] + " " if i in SIDE else ""))
    return "".join(out) + "1-0\n"
def run(job):
    port, size, state = job; w, h, extra = SIZES[size]
    with spawn:
        a = App.__new__(App); start = threading.Thread(target=a.__init__, args=(TAG, port, (LC0 if state == "lc0" else SF) + f'[window]\nwidth = {w}\nheight = {h}\nlayout = "nibbler"\n{extra}', "long.pgn"))
        start.start(); time.sleep(.2)
    start.join()
    def snap(n): time.sleep(.3); a.shot().save(f"{OUT}/{size}-{n}.png")
    try:
        for _ in range(47 if state == "lc0" else 49): a.key(RIGHT)  # 47: more than twelve legal moves
        if state == "sf": snap("off")
        with gpu if state == "lc0" else threading.Lock(): a.key(" "); time.sleep(5 if state == "lc0" else 2.5); snap(state); a.key(" ")
        if state == "sf": a.key("r"); snap("retry")
    finally: a.p.terminate(); a.p.wait()
    return size, state, [l for l in open(f"{a.tmp}/log").read().splitlines() if "mcp" not in l.lower()][:3]
if __name__ == "__main__":
    t0 = time.time()
    # `App` copies a fixture; this game lies beside the script instead.
    menus.shutil = type("S", (), {"copy": staticmethod(lambda f, d: open(f"{d}/long.pgn", "w").write(game()))})
    jobs = [(z, s) for z in SIZES for s in ("sf", "lc0")]
    jobs = [j for j in jobs if not only or any(o in "-".join(j) for o in only)]
    with ThreadPoolExecutor(8) as ex:
        for r in ex.map(run, [(9300 + i, *j) for i, j in enumerate(jobs)]): print(*r)
    print(f"{time.time() - t0:.0f} s")
