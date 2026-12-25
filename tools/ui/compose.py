# compose.py: makes the pictures for docs/screenshots from those of pictures.py, in target/ui/readme/final.
import os
from PIL import Image, ImageDraw, ImageFont
U = os.path.dirname(os.path.abspath(__file__)); S = os.path.dirname(os.path.dirname(U)) + "/target/ui/readme"; F = f"{S}/final"; os.makedirs(F, exist_ok=True)
font = ImageFont.truetype(__import__("glob").glob("/usr/share/fonts/**/NotoSans*Regular.ttf", recursive=True)[0] if __import__("glob").glob("/usr/share/fonts/**/NotoSans*Regular.ttf", recursive=True) else __import__("glob").glob("/usr/share/fonts/**/*Sans*.ttf", recursive=True)[0], 19)
def save(im, name):
    im = im.convert("RGB"); im.save(f"{F}/{name}", optimize=True); a = os.path.getsize(f"{F}/{name}")
    p = im.quantize(256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.FLOYDSTEINBERG if name == "drawings-themes.png" else Image.Dither.NONE); p.save(f"{F}/p-{name}", optimize=True); print(name, im.size, a, os.path.getsize(f"{F}/p-{name}"))
for src, dst in {"classic-b": "layout-classic", "nibbler-b": "layout-nibbler", "retry-1": "retry", "editor-1": "board-editor", "drawings": "drawings-themes", "prefs-board": "preferences-board", "prefs-analysis": "preferences-analysis"}.items(): save(Image.open(f"{S}/{src}.png"), dst + ".png")
shot = Image.open(f"{U}/games/screenshot.png").convert("RGB"); ed = Image.open(f"{S}/image-editor.png").convert("RGB")
h = 540; ed2 = ed.resize((round(ed.width * h / ed.height), h), Image.LANCZOS); shot2 = shot.crop((0, 0, 700, 540))
W = 24 + shot2.width + 64 + ed2.width + 24; im = Image.new("RGB", (W, h + 80), (18, 21, 27)); d = ImageDraw.Draw(im)
d.text((24, 18), "1. A screenshot with a chessboard", font=font, fill=(226, 232, 240)); d.text((24 + shot2.width + 64, 18), "2. The recognised position in the board editor", font=font, fill=(226, 232, 240))
im.paste(shot2, (24, 56)); im.paste(ed2, (24 + shot2.width + 64, 56))
for box in ((24, 56, 24 + shot2.width, 56 + h), (24 + shot2.width + 64, 56, 24 + shot2.width + 64 + ed2.width, 56 + h)): d.rectangle(box, outline=(58, 66, 80), width=1)
x, y = 24 + shot2.width + 12, 56 + h // 2; d.rectangle((x, y - 3, x + 24, y + 3), fill=(59, 130, 246)); d.polygon([(x + 24, y - 12), (x + 40, y), (x + 24, y + 12)], fill=(59, 130, 246))
save(im, "image-import.png")
