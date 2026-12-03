# kind: strategy
# Swing entries when 8 > 21 > 55 EMAs are stacked; exit on a close below the 21 EMA.
e1 = ema(close, param("fast", 8))
e2 = ema(close, param("mid", 21))
e3 = ema(close, param("slow", 55))
in_pos = False
for i in range(len(close)):
    stacked = e1[i] > e2[i] and e2[i] > e3[i]
    if not in_pos and stacked:
        in_pos = True
        signal(i, "buy", stop=e3[i], note="EMAs stacked bullish")
    elif in_pos and close[i] < e2[i]:
        in_pos = False
        signal(i, "close", note="Close below 21 EMA")
plot("EMA 8", e1, color="#4f8cff")
plot("EMA 21", e2, color="#a78bfa")
plot("EMA 55", e3, color="#f5a524")
