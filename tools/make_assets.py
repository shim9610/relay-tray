"""assets/source.png(힉스필드 생성 원본)에서 배포용 아이콘을 만든다. Pillow가 필요하다."""
from pathlib import Path
from PIL import Image, ImageChops, ImageDraw

A = Path(__file__).resolve().parent.parent / "assets"
S = 1024


def rounded(size, radius, inset=0):
    big = Image.new("L", (size * 4, size * 4), 0)
    i = inset * 4
    ImageDraw.Draw(big).rounded_rectangle((i, i, size * 4 - 1 - i, size * 4 - 1 - i), radius * 4, fill=255)
    return big.resize((size, size), Image.LANCZOS)


src = Image.open(A / "source.png").convert("RGB")
# 흰 배경에서 어두운 타일만 잘라낸다.
box = src.convert("L").point(lambda v: 255 if v < 128 else 0).getbbox()
tile = src.crop(box).resize((S, S), Image.LANCZOS)

app = tile.convert("RGBA")
app.putalpha(rounded(S, 262, 5))
app.resize((256, 256), Image.LANCZOS).save(A / "icon.png", optimize=True)

# 작은 크기에서는 여백을 줄여 글리프를 키운 판을 쓴다.
glyph = tile.convert("L").point(lambda v: max(0, min(255, (v - 120) * 2)))
inner = Image.new("L", (S, S), 0)
ImageDraw.Draw(inner).rectangle((100, 100, S - 100, S - 100), fill=255)
glyph = ImageChops.multiply(glyph, inner)  # 타일 바깥 흰 모서리 제외
g = glyph.getbbox()
glyph = glyph.crop(g)
w = 860
h = round(w * glyph.height / glyph.width)
glyph = glyph.resize((w, h), Image.LANCZOS)
mask = Image.new("L", (S, S), 0)
mask.paste(glyph, ((S - w) // 2, (S - h) // 2))
small = Image.composite(Image.new("RGB", (S, S), (250, 247, 242)), Image.new("RGB", (S, S), (29, 31, 33)), mask).convert("RGBA")
small.putalpha(rounded(S, 200))
tray = small.resize((64, 64), Image.LANCZOS)
tray.save(A / "tray.png", optimize=True)
(A / "tray.rgba").write_bytes(tray.tobytes())

frames = [(small if s <= 24 else app).resize((s, s), Image.LANCZOS) for s in (16, 20, 24, 32, 48, 64, 128, 256)]
frames[-1].save(A / "icon.ico", sizes=[f.size for f in frames], append_images=frames[:-1])
app.save(A / "icon.icns")
