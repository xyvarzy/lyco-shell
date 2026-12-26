import glob, math
from PIL import Image

frames = sorted(glob.glob(r"E:\All About Project\lyco-shell\assets\animation\evening_frames\frame_*.png"))
if not frames:
    raise FileNotFoundError("Folder evening_frames kosong.")

imgs = [Image.open(f).convert("RGBA") for f in frames]
w, h = imgs[0].size
cols = 16
rows = math.ceil(len(imgs) / cols)

sheet = Image.new("RGBA", (cols * w, rows * h), (0, 0, 0, 0))
for i, img in enumerate(imgs):
    r, c = divmod(i, cols)
    sheet.paste(img, (c * w, r * h))

out = r"E:\All About Project\lyco-shell\assets\animation\evening_sheet.webp"
sheet.save(out, "WEBP", quality=90, method=6)
print(f"Evening selesai! {len(imgs)} frame -> grid {cols}x{rows} ({cols*w}x{rows*h} px)")
