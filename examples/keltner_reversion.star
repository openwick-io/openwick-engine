# kind: strategy
# Keltner channel mean reversion: buy closes below the lower channel, exit at the EMA.
mid = ema(close, param("length", 20))
a = atr(param("atr_len", 20))
k = param("mult", 2.0)
lower = sub(mid, mul(a, k))
upper = add(mid, mul(a, k))
in_pos = False
for i in range(len(close)):
    if not in_pos and close[i] < lower[i]:
        in_pos = True
        signal(i, "buy", stop=close[i] - a[i], target=mid[i], note="Below lower Keltner")
    elif in_pos and close[i] >= mid[i]:
        in_pos = False
        signal(i, "close", note="Reverted to the mean")
plot("Upper", upper, color="#8b95a7")
plot("Middle", mid, color="#f5a524")
plot("Lower", lower, color="#8b95a7")
