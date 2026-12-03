# kind: strategy
# Classic trend following: go long when the fast EMA crosses above the slow EMA.
fast = ema(close, param("fast", 12))
slow = ema(close, param("slow", 26))
stop_pct = param("stop_pct", 3.0)
up = crossover(fast, slow)
dn = crossunder(fast, slow)
for i in range(len(close)):
    if up[i]:
        signal(i, "buy", stop=close[i] * (1.0 - stop_pct / 100.0), note="EMA cross up")
    if dn[i]:
        signal(i, "sell", note="EMA cross down")
plot("Fast EMA", fast, color="#4f8cff")
plot("Slow EMA", slow, color="#f5a524")
