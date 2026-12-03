# kind: indicator
# Supertrend-style trailing line from ATR bands (no signals, just the line).
mult = param("mult", 3.0)
a = atr(param("atr_len", 10))
direction = 1
line = []
for i in range(len(close)):
    mid = (high[i] + low[i]) / 2.0
    if i == 0 or is_nan(a[i]) or is_nan(a[i - 1]):
        line.append(mid)
        continue
    prev = line[i - 1]
    if direction == 1:
        t = max(prev, mid - mult * a[i])
        if close[i] < t:
            direction = -1
            line.append(mid + mult * a[i])
        else:
            line.append(t)
    else:
        t = min(prev, mid + mult * a[i])
        if close[i] > t:
            direction = 1
            line.append(mid - mult * a[i])
        else:
            line.append(t)
plot("Supertrend", line, color="#22c55e")
