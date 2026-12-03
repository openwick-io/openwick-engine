# kind: strategy
# Volume-confirmed trend: long while OBV is above its EMA and price is above the 50 EMA.
o = obv()
o_ma = ema(o, param("obv_len", 20))
p_ma = ema(close, param("price_len", 50))
in_pos = False
for i in range(len(close)):
    if not in_pos and o[i] > o_ma[i] and close[i] > p_ma[i]:
        in_pos = True
        signal(i, "buy", stop=p_ma[i] * 0.98, note="OBV and price trend aligned")
    elif in_pos and o[i] < o_ma[i]:
        in_pos = False
        signal(i, "close", note="OBV lost its trend")
plot("OBV", o, color="#4f8cff", pane="new")
plot("OBV EMA", o_ma, color="#f5a524", pane="new")
