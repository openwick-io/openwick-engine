# kind: strategy
# MACD signal-line crosses, traded only in the direction of the 100 EMA.
m = macd(close, param("fast", 12), param("slow", 26), param("signal", 9))
trend = ema(close, param("trend", 100))
up = crossover(m["macd"], m["signal"])
dn = crossunder(m["macd"], m["signal"])
for i in range(len(close)):
    if up[i] and close[i] > trend[i]:
        signal(i, "buy", stop=trend[i], note="MACD bullish cross above trend")
    if dn[i]:
        signal(i, "sell", note="MACD bearish cross")
plot("MACD", m["macd"], color="#4f8cff", pane="new")
plot("Signal", m["signal"], color="#f5a524", pane="new")
