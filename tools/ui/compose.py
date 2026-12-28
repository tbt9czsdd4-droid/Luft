# compose.py: makes the pictures for docs/screenshots from those of pictures.py (all parts must be there), in target/ui/readme/final.
import os
from PIL import Image
U = os.path.dirname(os.path.abspath(__file__)); S = os.path.dirname(os.path.dirname(U)) + "/target/ui/readme"; F = f"{S}/final"; os.makedirs(F, exist_ok=True)
def save(im, name):
    im = im.convert("RGB"); im.save(f"{F}/{name}", optimize=True); a = os.path.getsize(f"{F}/{name}")
    p = im.quantize(256, method=Image.Quantize.MEDIANCUT, dither=Image.Dither.FLOYDSTEINBERG if name == "drawings-themes.png" else Image.Dither.NONE); p.save(f"{F}/p-{name}", optimize=True); print(name, im.size, a, os.path.getsize(f"{F}/p-{name}"))
Image.open(f"{S}/hero.png").convert("RGB").save(f"{F}/hero.webp", quality=95, method=6); print("hero.webp", os.path.getsize(f"{F}/hero.webp"))
for src, dst in {"nibbler-b": "layout-nibbler", "retry-1": "retry", "editor-1": "board-editor", "drawings": "drawings-themes", "smart-paste": "smart-paste"}.items(): save(Image.open(f"{S}/{src}.png"), dst + ".png")
