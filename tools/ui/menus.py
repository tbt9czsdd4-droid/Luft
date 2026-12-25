# menus.py [name part]: the dev builds "before" and "after" (build.sh) side by side: every menu and submenu
# in several states, compared pixel by pixel. The other scripts take `App`, which drives a dev build without a display, from here.
import base64, glob, io, json, os, shutil, subprocess, sys, tempfile, time, urllib.request
from concurrent.futures import ThreadPoolExecutor
from PIL import Image, ImageChops
tools=os.path.dirname(os.path.abspath(__file__)); root=os.path.dirname(os.path.dirname(tools)); work=f"{root}/target/ui"; out=f"{work}/menus"; scratch=f"{work}/tmp"; only=sys.argv[1:]
os.makedirs(out,exist_ok=True); os.makedirs(scratch,exist_ok=True)
CTRL,SHIFT,ALT,ESC,LEFT,RIGHT,UP,DOWN,BACK="\u0011","\u0010","\u0012","\u001b","\uf702","\uf703","\uf700","\uf701","\u0008"
ENGINES='[[engines]]\nid = "fake"\nname = "Test engine"\npath = "/nonexistent/engine"\n[[engines]]\nid = "two"\nname = "Second engine"\npath = "/nonexistent/two"\n'
# Lc0 is not in a standard place: LUFT_TEST_LC0 is the program, LUFT_TEST_LC0_NET the network.
LC0 = f'[[engines]]\nid = "lc0"\nname = "Lc0"\npath = "{os.environ.get("LUFT_TEST_LC0", "lc0")}"\nargs = ["--weights={os.environ.get("LUFT_TEST_LC0_NET", "")}"]\n'
class App:
    def __init__(s,tag,port,config,fixture):
        s.tmp=tempfile.mkdtemp(dir=scratch); s.cfg=f"{s.tmp}/config.toml"; open(s.cfg,"w").write(config); s.port=port
        if fixture: shutil.copy(f"{root}/tests/fixtures/{fixture}",s.tmp)  # a copy: the app may save over it
        env={k:v for k,v in os.environ.items() if k not in("DISPLAY","WAYLAND_DISPLAY")}
        env.update(SLINT_BACKEND="headless",SLINT_MCP_PORT=str(port),LUFT_CONFIG="config.toml",LUFT_ASSETS_DIR=f"{root}/assets",PATH=f"{tools}/fake:/usr/bin",ZENITY_FILE="saved.pgn",DBUS_SESSION_BUS_ADDRESS="unix:path=/nonexistent",HOME=s.tmp)
        s.p=subprocess.Popen([f"{work}/bin/luft-dev-{tag}"]+([fixture] if fixture else []),env=env,cwd=s.tmp,stdout=open(f"{s.tmp}/log","w"),stderr=subprocess.STDOUT)
        for _ in range(100):
            try: s.w=s.windows()[0]; break
            except Exception: time.sleep(0.1)
        time.sleep(1)
    def call(s,tool,**a):
        b=json.dumps({"jsonrpc":"2.0","id":1,"method":"tools/call","params":{"name":tool,"arguments":a}}).encode()
        r=urllib.request.Request(f"http://127.0.0.1:{s.port}/mcp",b,{"Content-Type":"application/json","Accept":"application/json, text/event-stream"})
        t=urllib.request.urlopen(r,timeout=20).read().decode(); d=json.loads(t[t.index("{"):])
        if "error" in d or d["result"].get("isError"): raise RuntimeError(json.dumps(d)[:400])
        return d["result"]["content"]
    def windows(s): d=json.loads(s.call("list_windows")[0]["text"]); return d.get("windowHandles") or d.get("windows") or d
    def shot(s):
        time.sleep(0.15)
        for c in s.call("take_screenshot",windowHandle=s.w,imageMimeType="image/png"):
            if c["type"]=="image": return Image.open(io.BytesIO(base64.b64decode(c["data"]))).convert("RGB")
    def key(s,t,*mods):
        if t=="w8": return time.sleep(0.8)
        for m in mods: s.call("dispatch_key_event",windowHandle=s.w,text=m,eventType="Press")
        s.call("dispatch_key_event",windowHandle=s.w,text=t,eventType="PressAndRelease")
        for m in mods: s.call("dispatch_key_event",windowHandle=s.w,text=m,eventType="Release")
    def click(s,x,y): s.call("click_at",windowHandle=s.w,position={"x":x,"y":y})
def tool_list(a):
    b=json.dumps({"jsonrpc":"2.0","id":1,"method":"tools/list"}).encode()
    r=urllib.request.Request(f"http://127.0.0.1:{a.port}/mcp",b,{"Content-Type":"application/json","Accept":"application/json, text/event-stream"}); t=urllib.request.urlopen(r,timeout=20).read().decode(); return json.loads(t[t.index("{"):])["result"]["tools"]
if __name__=="__main__" and only==["tools"]:
    a=App("after",9400,ENGINES,"lichess_game.pgn")
    try:
        for t in tool_list(a): print(t["name"],json.dumps(t["inputSchema"].get("properties",{}))[:420])
        a.shot().save(f"{out}/first.png")
    finally: a.p.terminate(); a.p.wait()
FAKE=f'[[engines]]\nid = "fake"\nname = "Fake engine"\npath = "{tools}/fake/engine.py"\n[[engines]]\nid = "two"\nname = "Second engine"\npath = "/nonexistent/two"\n'
KEYS='[shortcuts]\nfirst_move = "Home"\nflip_board = ""\nimport_link = "Primary+L"\nprev_move = "J"\n'
def handles(a,i):
    d=json.loads(a.call("find_elements_by_id",windowHandle=a.w,elementsId=i)[0]["text"]); return next((v for v in d.values() if isinstance(v,list)),[]) if isinstance(d,dict) else d
def move(a,x,y): a.call("move_pointer",windowHandle=a.w,position={"x":x,"y":y})
def open_menu(a,n):
    b=handles(a,"MenuBarItemBase::touch-area"); assert len(b)==7; a.call("click_element",elementHandle=b[n])
SUBMENUS=(199,231,304,418); LEFTS=(11,53,97,145,204,274,350)
def all_menus(a,shots,name):
    shots.append((name,a.shot()))
    for n in range(7):
        open_menu(a,n); shots.append((f"{name} menu {n}",a.shot()))
        if n==2:
            for y in SUBMENUS: move(a,LEFTS[2]+80,y); time.sleep(0.75); shots.append((f"{name} submenu {y}",a.shot()))
            a.key(ESC)
        a.key(ESC); move(a,500,690); 
def keys(*k): return lambda a:[(a.key(*x) if isinstance(x,tuple) else a.key(x)) for x in k]
STATES={
 "start":("", None, []),
 "game":(ENGINES,"lichess_game.pgn",[None,keys(RIGHT),keys(RIGHT,RIGHT,RIGHT,RIGHT,RIGHT),keys(DOWN),keys(RIGHT)]),
 "edits":(ENGINES,"lichess_game.pgn",[keys(RIGHT,RIGHT,("2",ALT)),keys(("z",CTRL)),keys("f","a","b")]),
 "retry":(ENGINES,"lichess_game.pgn",[keys("f","r")]),
 "typing":(ENGINES,"lichess_game.pgn",["comment"]),
 "help":(ENGINES,"lichess_game.pgn",[keys("?")]),
 "analysis dialog":(ENGINES,"lichess_game.pgn",[keys(("A",CTRL,SHIFT))]),
 "picker":(ENGINES,"lichess_study.pgn",[None,keys("\n")]),
 "keys":(ENGINES+KEYS,"lichess_game.pgn",[None,keys(RIGHT)]),
 "engine":(FAKE,"lichess_game.pgn",[keys(" ","w8"),keys("x","w8"),keys("t","w8")]),
}
def files(a):
    """Config with the saved games, and the log, without the temporary folder and the port."""
    return tuple(t.replace(a.tmp,"").replace(str(a.port),"") for t in (open(a.cfg).read()+"".join(open(f).read() for f in sorted(glob.glob(a.tmp+"/*.pgn"))),open(f"{a.tmp}/log").read()))
OPENED=6.2  # the message "Opened ..." goes away after 6 s; wait for that, so that both builds show the same
def state(tag,port,name):
    config,fixture,steps=STATES[name]; a=App(tag,port,config,fixture); shots=[]
    try:
        time.sleep(OPENED if fixture else 1)
        for i,s in enumerate(steps or [None]):
            if s=="comment": a.call("click_element",elementHandle=handles(a,"MainWindow::comment-input")[0])
            elif s: s(a)
            time.sleep(0.5); all_menus(a,shots,f"{name} {i}")
    finally: a.p.terminate(); a.p.wait()
    return shots,*files(a)
# Chooses every entry, in menu order, with the pointer and Enter. The rows' heights are fixed: 32 px, separators 9 px.
GROUPS=[[7,1],[2,2,1,1],[2,4,2,1,2,1],[3,4,3,2,2],[4,2,2,2,2],[2,1],[1,1]]
def rows():
    for m,groups in enumerate(GROUPS):
        y=46
        for g,n in enumerate(groups):
            for r in range(n): yield m,g,r,y+16; y+=32
            y+=9
def entries(tag,port,part):
    a=App(tag,port,FAKE,"lichess_study.pgn"); shots=[]
    try:
        a.key("\n"); time.sleep(OPENED); a.key(RIGHT); a.key(RIGHT); a.key(RIGHT); a.key(" "); time.sleep(1)
        def choose(m,y,sub=None):
            open_menu(a,m); move(a,LEFTS[m]+80,y); 
            if sub is not None: a.key("\n"); time.sleep(0.2); [a.key(DOWN) for _ in range(sub+1)]; shots.append((f"submenu {y} {sub}",a.shot()))
            a.key("\n"); time.sleep(0.45); shots.append((f"chose {m} {y} {sub}",a.shot())); a.key(ESC); a.key(ESC); open_menu(a,m); shots.append((f"after {m} {y} {sub}",a.shot())); a.key(ESC); a.key(ESC)
        for i,(m,g,r,y) in enumerate(rows()):
            half = "2b" if m==2 and y>240 else m
            if half not in part: continue
            if m==2 and y in(200,232,305,419) or (m==2 and any(abs(y-s)<4 for s in SUBMENUS)):
                for sub in range({0:3,1:6,2:2,3:2}[min(range(4),key=lambda k:abs(SUBMENUS[k]-y))]): choose(m,y,sub)
            else: choose(m,y)
    finally: a.p.terminate(); a.p.wait()
    return shots,*files(a)
def shortcuts(tag,port,part):
    a=App(tag,port,FAKE,"lichess_study.pgn"); shots=[]
    try:
        a.key("\n"); time.sleep(OPENED); a.key(" "); time.sleep(1)
        [a.key(RIGHT) for _ in range(5*part)]
        for k in [(RIGHT,),(RIGHT,),(DOWN,),(UP,),(LEFT,),(RIGHT,SHIFT),(LEFT,SHIFT),("m",),("M",SHIFT),(RIGHT,CTRL),(LEFT,CTRL),(RIGHT,),(RIGHT,),(BACK,),("r",CTRL),(UP,CTRL),("l",CTRL),(BACK,CTRL),("z",CTRL),("y",CTRL),("\uf704",),("\uf705",),("\uf706",),("\uf707",),("t",),("x",),("X",SHIFT),("f",),("a",),("b",),("c",),("c",CTRL),("C",CTRL,SHIFT),("v",CTRL),(" ",),(" ",),("s",CTRL),("S",CTRL,SHIFT),("o",CTRL),("A",CTRL,SHIFT),(ESC,),("?",),("f",),("n",CTRL),("?",),("?",),("?",),(ESC,),("n",CTRL),("e",CTRL),(",",CTRL)][part*26:part*26+26]:
            a.key(*k); time.sleep(.45); shots.append((f"key {k!r}",a.shot()))
        shots.append((f"windows {len(a.windows())}",a.shot()))
    finally: a.p.terminate(); a.p.wait()
    return shots,*files(a)
if __name__=="__main__" and only!=["tools"]:
    t0=time.time(); port=9410; jobs=[]
    todo=[(state,n) for n in STATES]+[(entries,(1,)),(entries,(2,)),(entries,("2b",)),(entries,(3,)),(entries,(0,)),(entries,(4,5,6)),(shortcuts,0),(shortcuts,1)]
    todo=[t for t in todo if not only or any(o in str(t[1])+t[0].__name__ for o in only)]
    with ThreadPoolExecutor(32) as ex:
        for f,n in todo:
            jobs.append((f"{f.__name__} {n}",ex.submit(f,"before",port,n),ex.submit(f,"after",port+1,n))); port+=2; time.sleep(0.1)
        total=bad=0
        for name,b,c in jobs:
            try: (b,bc,bl),(c,cc,cl)=b.result(),c.result()
            except Exception as e: print("CRASHED",name,repr(e)[:300]); bad+=1; continue
            wrong=[]
            for i,((n,x),(m,y)) in enumerate(zip(b,c)):
                box=ImageChops.difference(x,y).getbbox() if x.size==y.size else "size"
                y.save(f"{out}/{name.split('(')[0].strip()}-{i:03}.after.png".replace(" ","_")) if box or i%9==1 else None
                if box or n!=m: x.save(f"{out}/{name.split('(')[0].strip()}-{i:03}.before.png".replace(" ","_")); wrong.append(f"{i} {n}{'/'+m if n!=m else ''} {box}")
            distinct=len({x.tobytes() for _,x in b}); same=[n for (_,x),(n,y) in zip(b,b[1:]) if x.tobytes()==y.tobytes() and not n.startswith("after")]; same=[n for i,(n,x) in enumerate(b) if n.startswith("chose") and i+1<len(b) and i>1 and x.tobytes()==b[i-2][1].tobytes() and "sub" not in b[i-1][0] and b[i+1][1].tobytes()==b[i-1][1].tobytes()] if f"{name}".startswith("entries") else same
            print(f"{name}: {len(b)} pictures ({distinct} distinct), {len(wrong)} differ, same count {len(b)==len(c)}, config {bc==cc}, log {bl==cl}, no change: {same}",*wrong[:12],sep="\n    " if wrong else " ")
            total+=len(b); bad+=len(wrong)+(bc!=cc)+(bl!=cl)+(len(b)!=len(c))
            if bl!=cl: print("LOG",bl[-300:],"|",cl[-300:])
        print(f"{total} pictures, {'ALL EQUAL' if not bad else str(bad)+' DIFFERENCES'}, {time.time()-t0:.0f} s")
