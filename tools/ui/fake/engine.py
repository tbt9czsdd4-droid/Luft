#!/usr/bin/python3
# Answers every search with the same three lines.
import sys
for l in sys.stdin:
    l=l.strip()
    if l=="uci": print("id name Fake 1\nid author x\noption name MultiPV type spin default 1 min 1 max 5\noption name Threads type spin default 1 min 1 max 8\nuciok")
    elif l=="isready": print("readyok")
    elif l.startswith("position"): black=" b " in l or len(l.split(" moves ")[-1].split())%2==1 and " moves " in l
    elif l.startswith("go"):
        for i,m in enumerate(("g8f6","b8c6","d7d6") if black else ("g1f3","b1c3","d2d3")): print(f"info depth 12 seldepth 14 multipv {i+1} score cp {30-10*i} nodes 1000 nps 1000 time 1000 pv {m}")
    elif l=="stop": print("bestmove 0000")
    elif l=="quit": break
    sys.stdout.flush()
