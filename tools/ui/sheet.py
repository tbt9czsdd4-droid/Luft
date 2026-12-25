# sheet.py <out.png> <columns> <scale> <title=file>...: labelled contact sheet.
import sys
from PIL import Image, ImageDraw, ImageFont
out, cols, scale, items = sys.argv[1], int(sys.argv[2]), float(sys.argv[3]), sys.argv[4:]
import glob
fonts = glob.glob("/usr/share/fonts/**/*Sans*Bold.ttf", recursive=True) + glob.glob("/usr/share/fonts/**/*.ttf", recursive=True)
font = ImageFont.truetype(fonts[0], 20)
cells = []
for it in items:
    t, f = it.split("=", 1); im = Image.open(f).convert("RGB"); cells.append((t, im.resize((int(im.width * scale), int(im.height * scale)), Image.LANCZOS)))
rows = [cells[i:i + cols] for i in range(0, len(cells), cols)]
cw = [max(r[c][1].width for r in rows if c < len(r)) for c in range(min(cols, len(cells)))]
rh = [max(i.height for _, i in r) + 36 for r in rows]
s = Image.new("RGB", (sum(cw) + 16 * (len(cw) + 1), sum(rh) + 16 * (len(rh) + 1)), "#8a919c"); d = ImageDraw.Draw(s); y = 16
for r, h in zip(rows, rh):
    x = 16
    for (t, im), w in zip(r, cw): d.text((x, y + 4), t, fill="black", font=font); s.paste(im, (x, y + 32)); x += w + 16
    y += h + 16
s.save(out); print(out, s.size)
