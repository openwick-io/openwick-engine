# kind: strategy
# Turtle-style: enter on a new N-bar high, exit on an M-bar low, 2 ATR initial stop.
hh = highest(high, param("entry", 20))
ll = lowest(low, param("exit", 10))
a = atr(20)
in_pos = False
for i in range(1, len(close)):
    if not in_pos and close[i] > hh[i - 1]:
        in_pos = True
        signal(i, "buy", stop=close[i] - 2.0 * a[i], note="New 20-bar high")
    elif in_pos and close[i] < ll[i - 1]:
        in_pos = False
        signal(i, "close", note="10-bar low exit")
plot("Entry channel", hh, color="#22c55e")
plot("Exit channel", ll, color="#f0616d")
