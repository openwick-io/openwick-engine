# kind: strategy
# Buy when RSI recovers from oversold inside a long-term uptrend; exit when it leaves overbought.
r = rsi(close, param("length", 14))
lo = param("oversold", 30.0)
hi = param("overbought", 70.0)
trend = sma(close, param("trend_len", 200))
in_pos = False
for i in range(1, len(close)):
    if not in_pos and r[i - 1] < lo and r[i] >= lo and close[i] > trend[i] * 0.9:
        in_pos = True
        signal(i, "buy", stop=close[i] * 0.95, target=close[i] * 1.06, note="RSI back above oversold")
    elif in_pos and r[i - 1] > hi and r[i] <= hi:
        in_pos = False
        signal(i, "close", note="RSI left overbought")
plot("Trend SMA", trend, color="#8b95a7")
