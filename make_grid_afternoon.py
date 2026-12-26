import glob, math
from PIL import Image

frames = sorted(glob.glob(r"E:\All About Project\lyco-shell\assets\animation\afternoon_frames\frame_*.png"))
if not frames:
    raise FileNotFoundError("Folder afternoon_frames kosong atau path salah.")

imgs = [Image.open(f).convert("RGBA") for f in frames]
w, h = imgs[0].size
n = len(imgs)
cols = 16
rows = math.ceil(n / cols)

sheet = Image.new("RGBA", (cols * w, rows * h), (0, 0, 0, 0))
for i, img in enumerate(imgs):
    r, c = divmod(i, cols)
    sheet.paste(img, (c * w, r * h))

out_path = r"E:\All About Project\lyco-shell\assets\animation\afternoon_sheet.png"
sheet.save(out_path)
print(f"Selesai! {n} frame -> grid {cols}x{rows} ({cols*w}x{rows*h} px)")
