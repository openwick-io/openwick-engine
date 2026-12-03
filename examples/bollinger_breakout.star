# kind: strategy
# Breakout above the upper Bollinger band, confirmed by above-average volume.
bb = bbands(close, param("length", 20), param("mult", 2.0))
vol_ma = sma(volume, 20)
vol_k = param("volume_factor", 1.2)
in_pos = False
for i in range(1, len(close)):
    if not in_pos and close[i] > bb["upper"][i] and close[i - 1] <= bb["upper"][i - 1] and volume[i] > vol_ma[i] * vol_k:
        in_pos = True
        signal(i, "buy", stop=bb["middle"][i], note="Close above upper band on strong volume")
    elif in_pos and close[i] < bb["middle"][i]:
        in_pos = False
        signal(i, "close", note="Back below the basis")
plot("Upper", bb["upper"], color="#8b95a7")
plot("Basis", bb["middle"], color="#f5a524")
plot("Lower", bb["lower"], color="#8b95a7")
