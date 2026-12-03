# kind: strategy
# Volatility squeeze: wait for the tightest Bollinger width in N bars, trade the expansion.
bb = bbands(close, param("length", 20), 2.0)
width = div(sub(bb["upper"], bb["lower"]), bb["middle"])
min_w = lowest(width, param("lookback", 120))
squeezed = False
for i in range(1, len(close)):
    if width[i] <= min_w[i] * 1.05:
        squeezed = True
    if squeezed and close[i] > bb["upper"][i]:
        squeezed = False
        signal(i, "buy", stop=bb["middle"][i], note="Squeeze released upward")
    elif squeezed and close[i] < bb["lower"][i]:
        squeezed = False
        signal(i, "sell", stop=bb["middle"][i], note="Squeeze released downward")
plot("Band width", width, color="#a78bfa", pane="new")
