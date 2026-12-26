import math
import struct
import wave

sr = 44100
duration = 4.0  # total 4 detik
offsets = [0.0, 2.0]  # bunyi di detik 0.0 dan 2.0 (tiap 2 detik)
motif = [
    (0.00, 523.25),  # C5
    (0.18, 659.25),  # E5
    (0.36, 783.99),  # G5
    (0.54, 1046.50), # C6
]

n_samples = int(sr * duration)
samples = [0.0] * n_samples

for offset in offsets:
    for start, freq in motif:
        start_i = int((offset + start) * sr)
        note_len = int(1.1 * sr)
        for i in range(note_len):
            idx = start_i + i
            if idx >= n_samples:
                break
            t = i / sr
            attack = min(1.0, t / 0.01)
            decay = math.exp(-t * 4.5)
            env = attack * decay
            tone = math.sin(2 * math.pi * freq * t) + 0.18 * math.sin(2 * math.pi * freq * 2 * t)
            samples[idx] += tone * env * 0.28

# Fade-out tipis 40 ms di ujung agar loop mulus tanpa click
fade_len = int(0.04 * sr)
for i in range(fade_len):
    idx = n_samples - fade_len + i
    samples[idx] *= 1.0 - (i / fade_len)

out_file = "alram2.wav"
with wave.open(out_file, "w") as wf:
    wf.setnchannels(1)
    wf.setsampwidth(2)
    wf.setframerate(sr)
    for s in samples:
        clamped = max(-1.0, min(1.0, s))
        wf.writeframes(struct.pack("<h", int(clamped * 32767)))

print(f"Selesai: {out_file} (4 detik, bunyi tiap 2 detik)")
