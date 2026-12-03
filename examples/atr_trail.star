# kind: strategy
# Supertrend-style ATR trailing stop: flips long/short when price closes through the trail.
mult = param("mult", 3.0)
a = atr(param("atr_len", 10))
direction = 1
trail = []
for i in range(len(close)):
    mid = (high[i] + low[i]) / 2.0
    if i == 0 or is_nan(a[i]):
        trail.append(close[i])
        continue
    if is_nan(a[i - 1]):
        trail.append(mid - mult * a[i])
        continue
    prev = trail[i - 1]
    if direction == 1:
        t = max(prev, mid - mult * a[i])
        if close[i] < t:
            direction = -1
            trail.append(mid + mult * a[i])
            signal(i, "sell", note="Trend flipped down")
        else:
            trail.append(t)
    else:
        t = min(prev, mid + mult * a[i])
        if close[i] > t:
            direction = 1
            trail.append(mid - mult * a[i])
            signal(i, "buy", stop=mid - mult * a[i], note="Trend flipped up")
        else:
            trail.append(t)
plot("ATR trail", trail, color="#22c55e")
