# kind: strategy
# Connors-style RSI(2) pullback in an uptrend; exit on a close above the 5 SMA.
r = rsi(close, 2)
trend = sma(close, param("trend_len", 200))
exit_ma = sma(close, 5)
entry = param("entry_level", 10.0)
in_pos = False
for i in range(len(close)):
    if not in_pos and close[i] > trend[i] and r[i] < entry:
        in_pos = True
        signal(i, "buy", stop=close[i] * 0.94, note="RSI(2) pullback in uptrend")
    elif in_pos and close[i] > exit_ma[i]:
        in_pos = False
        signal(i, "close", note="Close above 5 SMA")
plot("200 SMA", trend, color="#8b95a7")
