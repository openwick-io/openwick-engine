# kind: strategy
# Intraday scalper: fade stretches below VWAP, take profit back at VWAP.
v = vwap()
sd = stdev(close, param("length", 30))
k = param("band", 2.0)
in_pos = False
for i in range(len(close)):
    lower = v[i] - k * sd[i]
    if not in_pos and close[i] < lower:
        in_pos = True
        signal(i, "buy", stop=close[i] - 1.5 * sd[i], target=v[i], note="Stretched below VWAP")
    elif in_pos and close[i] >= v[i]:
        in_pos = False
        signal(i, "close", note="Back at VWAP")
plot("VWAP", v, color="#f5a524")
