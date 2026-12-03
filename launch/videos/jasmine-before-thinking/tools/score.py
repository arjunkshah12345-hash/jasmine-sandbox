"""Original score for jasmine-before-thinking. python3 tools/score.py

112 bpm, A minor. Different arrangement from jasmine-launch (seed 21, no petal-drop motif).
"""
import numpy as np
from scipy.signal import butter, sosfilt
import wave, os

SR = 44100
DUR = 42.0
N = int(SR * DUR)
BEAT = 60.0 / 112.0
rng = np.random.default_rng(21)
L = np.zeros(N)
R = np.zeros(N)


def t_(d):
    return np.arange(int(d * SR)) / SR


def add(sig, at, gain=1.0, pan=0.0):
    i = int(at * SR)
    if i >= N:
        return
    sig = sig[: N - i]
    L[i : i + len(sig)] += sig * gain * np.sqrt(0.5 * (1 - pan))
    R[i : i + len(sig)] += sig * gain * np.sqrt(0.5 * (1 + pan))


def filt(x, kind, f, order=2):
    return sosfilt(butter(order, f, kind, fs=SR, output="sos"), x)


def hz(m):
    return 440.0 * 2 ** ((m - 69) / 12)


def saw(f, d, detune=0.0):
    t = t_(d)
    ph = (f * (1 + detune)) * t
    return 2 * (ph - np.floor(ph + 0.5))


def kick(big=False):
    d = 0.85 if big else 0.38
    t = t_(d)
    f = 42 + 120 * np.exp(-t * 30)
    ph = 2 * np.pi * np.cumsum(f) / SR
    s = np.sin(ph) * np.exp(-t * (3.8 if big else 9))
    s[:50] += np.linspace(0.55, 0, 50)
    return np.tanh(s * 1.5)


def hat(open_=False):
    d = 0.14 if open_ else 0.04
    n = filt(rng.standard_normal(int(d * SR)), "highpass", 7800)
    return n * np.exp(-t_(d) * (20 if open_ else 95))


def tick():
    d = 0.06
    n = filt(rng.standard_normal(int(d * SR)), "bandpass", [2200, 5000])
    return n * np.exp(-t_(d) * 70) * 0.55


def pluck(m, d=0.28):
    s = saw(hz(m), d) * 0.5 + saw(hz(m), d, 0.0035) * 0.5
    s = filt(s, "lowpass", 2800)
    return s * np.exp(-t_(d) * 12)


def pad(notes, d):
    t = t_(d)
    s = np.zeros_like(t)
    for m in notes:
        s += np.sin(2 * np.pi * hz(m) * t) * 0.22
        s += saw(hz(m), d, 0.002) * 0.08
    s = filt(s, "lowpass", 1800)
    env = np.minimum(1, t * 2) * np.exp(-np.maximum(0, t - (d - 0.8)) * 3)
    return s * env


def riser(d=2.0):
    t = t_(d)
    n = filt(rng.standard_normal(len(t)), "highpass", 400)
    return n * (t / d) ** 2 * 0.35


def impact():
    k = kick(True) * 0.9
    n = filt(rng.standard_normal(len(k)), "lowpass", 300) * np.exp(-t_(len(k) / SR) * 8) * 0.4
    return k + n


# --- arrangement ---
# tense ticks through wait (0-9), drop at restore (9), groove 13-28, claim riser, end hit 35
for i in range(int(DUR / BEAT)):
    at = i * BEAT
    add(tick(), at, 0.22 if at < 9 else 0.12, pan=-0.2)
    if i % 2 == 0 and at < 9:
        add(hat(), at + BEAT * 0.5, 0.18, pan=0.3)

for i in range(8, int(9 / BEAT)):
    add(kick(), i * BEAT, 0.35)

# restore drop
add(impact(), 9.0, 1.0)
add(pad([57, 60, 64, 67], 4.0), 9.0, 0.55)
for j, m in enumerate([69, 72, 76, 79]):
    add(pluck(m, 0.4), 9.15 + j * 0.12, 0.4, pan=-0.3 + j * 0.2)

# groove under race + loop
chords = [[57, 60, 64], [53, 57, 60], [48, 52, 55], [55, 59, 62]]
for bar in range(4, 16):
    root = chords[bar % 4]
    at = bar * BEAT * 4
    if at > 34:
        break
    add(pad(root, BEAT * 4.2), at, 0.28)
    for k in range(4):
        add(kick(), at + k * BEAT, 0.42 if k == 0 else 0.28)
        add(hat(), at + k * BEAT + BEAT * 0.5, 0.2)
        if k in (1, 3):
            add(pluck(root[k % 3] + 12, 0.25), at + k * BEAT, 0.22, pan=(-1) ** k * 0.35)

# pops on 100ms land ~15.5 and exec ~23
add(pluck(81, 0.35), 15.5, 0.55)
add(pluck(84, 0.3), 15.7, 0.35)
add(pluck(76, 0.3), 22.8, 0.45)
add(riser(2.2), 26.5, 0.7)
add(impact(), 35.0, 1.05)
add(pad([57, 60, 64, 69], 6.5), 35.0, 0.5)

# soft limiting + fade
stereo = np.stack([L, R], axis=1)
peak = np.max(np.abs(stereo)) + 1e-9
stereo = np.tanh(stereo / peak * 1.15) * 0.89
fade = np.linspace(1, 0, int(1.8 * SR))
stereo[-len(fade) :, 0] *= fade
stereo[-len(fade) :, 1] *= fade
# target ~-15 LUFS-ish rough gain
stereo *= 0.55

out = os.path.join(os.path.dirname(__file__), "..", "assets", "audio", "score.wav")
os.makedirs(os.path.dirname(out), exist_ok=True)
pcm = (np.clip(stereo, -1, 1) * 32767).astype(np.int16)
with wave.open(out, "wb") as w:
    w.setnchannels(2)
    w.setsampwidth(2)
    w.setframerate(SR)
    w.writeframes(pcm.tobytes())
print("wrote", out, "dur", DUR)
