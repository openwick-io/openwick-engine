# kind: indicator
# OBV divergence: +1 when price falls while OBV rises (bullish), -1 for the opposite.
length = param("length", 14)
o = obv()
price_roc = roc(close, length)
obv_change = change(o, length)
div_line = []
for i in range(len(close)):
    if price_roc[i] < 0.0 and obv_change[i] > 0.0:
        div_line.append(1.0)
    elif price_roc[i] > 0.0 and obv_change[i] < 0.0:
        div_line.append(-1.0)
    else:
        div_line.append(0.0)
plot("Divergence", div_line, color="#22c55e", pane="new")
plot("OBV", o, color="#4f8cff", pane="new")
