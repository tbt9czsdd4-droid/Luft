# check_readme.py: shortcuts, links, pictures, and names in the README against the code.
import os, re
R = os.path.dirname(os.path.dirname(os.path.dirname(os.path.abspath(__file__)))); md = open(f"{R}/README.md").read()
# 1. The shortcuts in the table must be defaults of the catalogue. The table has only the most important ones; `?` in the app shows all.
src = open(f"{R}/crates/app/src/keymap.rs").read(); cat = src[src.index("pub fn shortcut_catalog"):src.index("pub fn shortcut_spec_by_id")]
tables = md[md.index("## Shortcuts"):md.index("## Settings")]
listed = set(re.findall(r"`([^`]+)`", tables)); used = set()
def chord(e):
    m = re.fullmatch(r"KeyChord::(\w+)\((.*)\)", e); mod, key = m.groups()
    c = re.fullmatch(r"Key::char\('(.)'\)", key); f = re.fullmatch(r"Key::F\((\d+)\)", key)
    k = c[1].upper() if c else f"F{f[1]}" if f else {"Key::Escape": "Esc"}.get(key, key.split("::")[1])
    return {"unmodified": "", "shift": "Shift+", "primary": "Ctrl+", "primary_shift": "Ctrl+Shift+", "alt": "Alt+"}[mod] + k
n = 0; left_out = []
for label, d in re.findall(r'label: "([^"]+)".*?default_chord: (None|Some\(.*?\)\)?\)?),\n', cat, re.S):
    if d == "None": print("no default:", label); continue
    n += 1; k = chord(d[5:-1]); used.add(k)
    if k not in listed and not re.fullmatch(r"Alt\+[2-5]", k): left_out.append(f"{label} {k}")
print("defaults not in the table:", ", ".join(left_out)); print(n, "defaults in the code; in the table but not in the code:", sorted(x for x in listed - used if re.match(r"(Ctrl|Shift|Alt)\+|[A-Z?+-]$|F\d", x)))
# 2. Links, anchors, and pictures.
heads = {re.sub(r"[^\w\- ]", "", h.lower()).strip().replace(" ", "-") for h in re.findall(r"^#+ (.+)$", md, re.M)}
for l in re.findall(r"\]\(([^)]+)\)", md):
    if l.startswith("#"): ok = l[1:] in heads
    elif l.startswith("http"): continue
    else: ok = os.path.exists(f"{R}/{l}")
    if not ok: print("BROKEN", l)
pics = set(re.findall(r"docs/screenshots/([\w-]+\.\w+)", md)); print("pictures unused:", set(os.listdir(f"{R}/docs/screenshots")) - pics)
# 3. Names of menus and settings must exist in the program.
ui = "".join(open(os.path.join(p, f)).read() for d in ("crates/app/src", "crates/app/ui") for p, _, fs in os.walk(f"{R}/{d}") for f in fs if f.endswith((".rs", ".slint")))
for b in set(re.findall(r"\*\*([^*]+?)\*\*", md)):
    for part in b.split(" → "):
        t = part.rstrip(":").replace("…", "...")
        if " → " in b or t[0].isupper() and t in ("Rotate 180°", "Adjust Crop", "Fast image paste", "+ Add Engine", "WeightsFile", "Ask about unsaved changes"): print(("ok      " if f'"{t}"' in ui else "UNKNOWN ") + b, "|", t)
print(len(md.split()), "words, before:", os.popen(f"git -C {R} show HEAD:README.md | wc -w").read().strip())
