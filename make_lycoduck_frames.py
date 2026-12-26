import os
import cv2
import numpy as np
from collections import deque
from PIL import Image

VIDEO_PATH = r"E:\All About Project\lyco-shell\assets\animation\Afternoon.mp4"
OUT_DIR = r"E:\All About Project\lyco-shell\assets\animation\afternoon_frames"
SHEET_PATH = r"E:\All About Project\lyco-shell\assets\animation\afternoon_sheet.png"
TARGET_FPS = 18          # cukup mulus & ringan untuk notch
TARGET_SIZE = 256        # ukuran per frame (256x256 sudah tajam)
BLACK_THRESH = 28        # toleransi piksel hitam (#000000); naikkan ke 35–42 jika masih ada pinggiran gelap

os.makedirs(OUT_DIR, exist_ok=True)
cap = cv2.VideoCapture(VIDEO_PATH)
if not cap.isOpened():
    raise FileNotFoundError(f"Video tidak bisa dibuka: {VIDEO_PATH}")

src_fps = cap.get(cv2.CAP_PROP_FPS) or 24.0
step = max(1, round(src_fps / TARGET_FPS))

frames_rgba = []
idx = 0
saved = 0

while True:
    ret, bgr = cap.read()
    if not ret:
        break
    if idx % step == 0:
        rgb = cv2.cvtColor(bgr, cv2.COLOR_BGR2RGB)
        h, w, _ = rgb.shape

        is_dark = (rgb[:, :, 0] < BLACK_THRESH) & (rgb[:, :, 1] < BLACK_THRESH) & (rgb[:, :, 2] < BLACK_THRESH)
        visited = np.zeros((h, w), dtype=bool)
        q = deque()

        # Mulai flood-fill dari semua tepi gambar
        for x in range(w):
            if is_dark[0, x]: q.append((0, x)); visited[0, x] = True
            if is_dark[h-1, x]: q.append((h-1, x)); visited[h-1, x] = True
        for y in range(h):
            if is_dark[y, 0]: q.append((y, 0)); visited[y, 0] = True
            if is_dark[y, w-1]: q.append((y, w-1)); visited[y, w-1] = True

        while q:
            y, x = q.popleft()
            for ny, nx in ((y-1, x), (y+1, x), (y, x-1), (y, x+1)):
                if 0 <= ny < h and 0 <= nx < w and not visited[ny, nx] and is_dark[ny, nx]:
                    visited[ny, nx] = True
                    q.append((ny, nx))

        alpha = np.where(visited, 0, 255).astype(np.uint8)
        rgba = np.dstack((rgb, alpha))

        # Crop persegi di tengah agar rasio 1:1 tidak gepeng
        min_side = min(h, w)
        y0 = (h - min_side) // 2
        x0 = (w - min_side) // 2
        cropped = rgba[y0:y0+min_side, x0:x0+min_side]

        img = Image.fromarray(cropped, mode="RGBA").resize((TARGET_SIZE, TARGET_SIZE), Image.Resampling.LANCZOS)
        img.save(os.path.join(OUT_DIR, f"frame_{saved:03d}.png"))
        frames_rgba.append(img)
        saved += 1
    idx += 1

cap.release()

if frames_rgba:
    sheet = Image.new("RGBA", (TARGET_SIZE * len(frames_rgba), TARGET_SIZE), (0, 0, 0, 0))
    for i, fr in enumerate(frames_rgba):
        sheet.paste(fr, (i * TARGET_SIZE, 0))
    sheet.save(SHEET_PATH)

print(f"Selesai! {saved} frame disimpan ke:")
print(f" - Sequence : {OUT_DIR}")
print(f" - Sheet    : {SHEET_PATH}")
