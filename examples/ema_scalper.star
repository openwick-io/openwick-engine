# kind: strategy
# Fast 9/21 EMA scalper with fixed percentage stop and target.
fast = ema(close, param("fast", 9))
slow = ema(close, param("slow", 21))
stop_pct = param("stop_pct", 0.4)
target_pct = param("target_pct", 0.8)
up = crossover(fast, slow)
dn = crossunder(fast, slow)
for i in range(len(close)):
    if up[i]:
        signal(
            i,
            "buy",
            stop=close[i] * (1.0 - stop_pct / 100.0),
            target=close[i] * (1.0 + target_pct / 100.0),
            note="9/21 cross up",
        )
    if dn[i]:
        signal(i, "close", note="9/21 cross down")
plot("EMA 9", fast, color="#4f8cff")
plot("EMA 21", slow, color="#f5a524")
